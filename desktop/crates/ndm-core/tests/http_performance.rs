//! Reproducible loopback comparison, deliberately separate from correctness tests.
//! cargo test --release -p ndm-core --test http_performance -- --ignored --nocapture
//! Set NDM_TEST_OTHER_VOLUME to a writable directory on another volume to include
//! a cross-volume save. Each sample uses a new profile and temporary output.
//! Set NDM_TEST_MERGE_VOLUME for a paced 256 MiB, 64-part comparison only.
//! Add NDM_TEST_SAVE to pace 512 MiB at 90 MiB/s and measure final disk sync.
//! NDM_TEST_SAVE=large runs a single 1810 MiB spot check at the same limit.
//! With that check, NDM_TEST_STALL_LAST=1 delays the first final-range response by 12s.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Response, header},
    routing::get,
};
use bytes::Bytes;
use ndm_core::{DownloadProgress, HttpOptions, NewTask, ProxyMode, Store, TaskId, execute_http};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

const MIB: usize = 1024 * 1024;

#[derive(Clone, Copy)]
enum Server {
    Ranges,
    Redirect,
    Unvalidated,
    Stream,
}

fn respond(data: Bytes, mode: Server, headers: HeaderMap) -> Response<Body> {
    let mut response = Response::builder();
    let mut bytes = data;
    if !matches!(mode, Server::Stream)
        && let Some(range) = headers.get(header::RANGE)
    {
        let (start, end) = range
            .to_str()
            .unwrap()
            .strip_prefix("bytes=")
            .unwrap()
            .split_once('-')
            .unwrap();
        let start: usize = start.parse().unwrap();
        let end = end
            .parse::<usize>()
            .unwrap_or(bytes.len() - 1)
            .min(bytes.len() - 1);
        response = response.status(206).header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{}", bytes.len()),
        );
        if matches!(mode, Server::Ranges | Server::Redirect) {
            response = response.header(header::ETAG, "\"test-revision\"");
        }
        bytes = bytes.slice(start..=end);
    }
    let len = bytes.len();
    let chunks = (0..len)
        .step_by(8192)
        .map(move |start| Ok::<_, std::io::Error>(bytes.slice(start..(start + 8192).min(len))));
    response
        .header(header::CONTENT_LENGTH, len)
        .body(Body::from_stream(futures_util::stream::iter(chunks)))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "local timing comparison, use --release"]
async fn http_start_and_throughput() {
    let other_volume = std::env::var_os("NDM_TEST_OTHER_VOLUME");
    let mut cases = vec![
        ("small", 48 * 1024, Server::Ranges, 60, 16, false, None),
        ("parallel", 3 * MIB, Server::Ranges, 60, 16, false, None),
        ("known", 3 * MIB, Server::Ranges, 60, 16, true, None),
        ("redirect", 3 * MIB, Server::Redirect, 60, 16, true, None),
        ("single", 3 * MIB, Server::Ranges, 60, 1, false, None),
        (
            "unvalidated",
            3 * MIB,
            Server::Unvalidated,
            60,
            16,
            false,
            None,
        ),
        ("stream", 64 * MIB, Server::Stream, 0, 16, false, None),
        ("large", 64 * MIB, Server::Ranges, 0, 16, false, None),
    ];
    if let Some(root) = &other_volume {
        cases.push(("cross", 64 * MIB, Server::Ranges, 0, 16, false, Some(root)));
    }
    let merge_volume = std::env::var_os("NDM_TEST_MERGE_VOLUME");
    let save = merge_volume.is_some() && std::env::var_os("NDM_TEST_SAVE").is_some();
    let large = save && std::env::var("NDM_TEST_SAVE").as_deref() == Ok("large");
    let stall_last = large && std::env::var("NDM_TEST_STALL_LAST").as_deref() == Ok("1");
    if let Some(root) = &merge_volume {
        cases = if save {
            vec![(
                "save",
                if large { 1810 * MIB } else { 512 * MIB },
                Server::Ranges,
                0,
                16,
                true,
                Some(root),
            )]
        } else {
            vec![(
                "merge",
                256 * MIB,
                Server::Ranges,
                660,
                16,
                true,
                Some(root),
            )]
        };
    }
    for (name, size, mode, delay_ms, connections, known_size, root) in cases {
        let data = Bytes::from((0..size).map(|i| (i % 251) as u8).collect::<Vec<_>>());
        let requests = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut url = format!("http://{}/file", listener.local_addr().unwrap());
        let app = Router::new().route(
            "/file",
            get({
                let data = data.clone();
                let requests = requests.clone();
                let last_range = format!("-{}", size - 1);
                let stalled_at = Arc::new(std::sync::OnceLock::new());
                move |headers: HeaderMap| {
                    let probe = requests.fetch_add(1, Ordering::Relaxed) == 0;
                    let stall = stall_last
                        && headers
                            .get(header::RANGE)
                            .is_some_and(|r| r.as_bytes().ends_with(last_range.as_bytes()))
                        && match stalled_at.set(Instant::now()) {
                            Ok(()) => true,
                            Err(now) => {
                                println!(
                                    "last range requested again after {:?}",
                                    now - *stalled_at.get().unwrap()
                                );
                                false
                            }
                        };
                    let data = data.clone();
                    async move {
                        if stall {
                            tokio::time::sleep(Duration::from_secs(12)).await;
                        }
                        if delay_ms > 0 && !(name == "merge" && probe) {
                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        }
                        respond(data, mode, headers)
                    }
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut redirect = None;
        if matches!(mode, Server::Redirect) {
            let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let location = format!("{url}?sig=fixture");
            url = format!("http://{}/resolve", origin.local_addr().unwrap());
            let requests = requests.clone();
            let router = Router::new().route(
                "/resolve",
                get(move || {
                    requests.fetch_add(1, Ordering::Relaxed);
                    let location = location.clone();
                    async move {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        (
                            axum::http::StatusCode::FOUND,
                            [(header::LOCATION, location)],
                        )
                    }
                }),
            );
            redirect = Some(tokio::spawn(async move {
                axum::serve(origin, router).await.unwrap()
            }));
        }
        let mut first = Vec::new();
        let mut elapsed = Vec::new();
        let mut tail = Vec::new();
        let mut overlap = Vec::new();
        let mut sync = Vec::new();
        let mut publish = Vec::new();
        let rounds = if large {
            1
        } else if save {
            4
        } else {
            8
        };
        for round in 0..rounds {
            let temp = tempfile::tempdir().unwrap();
            let destination = match root {
                Some(root) => tempfile::tempdir_in(root).unwrap(),
                None => tempfile::tempdir().unwrap(),
            };
            let req = NewTask {
                url: url.clone(),
                destination: destination.path().to_owned(),
                suggested_filename: Some("test.bin".into()),
                source_url: None,
                expected_size: known_size.then_some(size as u64),
                headers: Default::default(),
            };
            let progress = DownloadProgress::default();
            let store = Store::open(&temp.path().join("tasks.db")).unwrap();
            let id = TaskId::new_v4();
            store.prepare(id, &req).unwrap();
            store.commit(id).unwrap();
            store.assign_workspace(id, Some(temp.path())).unwrap();
            let options = HttpOptions {
                proxy_mode: ProxyMode::Direct,
                max_connections: connections,
                max_bytes_per_second: save.then_some(90 * MIB as u64),
                ..Default::default()
            };
            let mut download = std::pin::pin!(execute_http(
                &store,
                id,
                &options,
                CancellationToken::new(),
                progress.clone(),
            ));
            requests.store(0, Ordering::Relaxed);
            let start = Instant::now();
            let mut first_body = None;
            let mut last_body = None;
            let mut syncing = None;
            let mut publishing = None;
            let mut timer = tokio::time::interval(Duration::from_millis(5));
            // Sample after polling the real transfer, without a polling timer or
            // measuring the server's first write as progress on the client.
            let output = std::future::poll_fn(|cx| {
                let result = download.as_mut().poll(cx);
                if save {
                    let _ = timer.poll_tick(cx);
                }
                if save || first_body.is_none() || (merge_volume.is_some() && last_body.is_none()) {
                    let snapshot = progress.snapshot();
                    if first_body.is_none() && snapshot.downloaded > 0 {
                        first_body = Some(start.elapsed());
                    }
                    if last_body.is_none() && snapshot.transferred == size as u64 {
                        last_body = Some((start.elapsed(), snapshot.merged));
                    }
                    if snapshot.phase == ndm_core::ProgressPhase::Finalizing {
                        syncing.get_or_insert_with(|| start.elapsed());
                    }
                    if snapshot
                        .http
                        .is_some_and(|s| s.stage == ndm_core::HttpStage::Publish)
                    {
                        publishing.get_or_insert_with(|| start.elapsed());
                    }
                }
                result
            })
            .await
            .unwrap();
            let duration = start.elapsed();
            if stall_last {
                let snapshot = progress.snapshot();
                assert_eq!(snapshot.http.unwrap().tail_header_retries, 1);
                assert_eq!(snapshot.transferred, size as u64);
            }
            use std::io::Read;
            let mut actual = std::fs::File::open(output).unwrap();
            assert_eq!(actual.metadata().unwrap().len(), size as u64);
            let mut buffer = vec![0; MIB];
            for expected in data.chunks(MIB) {
                actual.read_exact(&mut buffer[..expected.len()]).unwrap();
                assert!(&buffer[..expected.len()] == expected);
            }
            if large || round > 0 {
                if save {
                    let published = publishing.unwrap_or(duration);
                    sync.push(published.saturating_sub(syncing.unwrap_or(published)));
                    publish.push(duration - published);
                }
                if merge_volume.is_some() {
                    let (last, staged) = last_body.unwrap();
                    tail.push(duration - last);
                    overlap.push(staged);
                }
                first.push(first_body.unwrap());
                elapsed.push(duration);
            }
        }
        first.sort_unstable();
        elapsed.sort_unstable();
        tail.sort_unstable();
        if save {
            sync.sort_unstable();
            publish.sort_unstable();
            println!(
                "final sync={:?} publish+cleanup={:?}",
                sync[sync.len() / 2],
                publish[publish.len() / 2]
            );
        }
        overlap.sort_unstable();
        if !tail.is_empty() {
            println!(
                "{name}: tail={:.2} ms staged={:.1}%",
                tail[tail.len() / 2].as_secs_f64() * 1000.,
                overlap[overlap.len() / 2] as f64 * 100. / size as f64
            );
        }
        let secs = elapsed[elapsed.len() / 2].as_secs_f64();
        println!(
            "{name}: first={:.2} ms total={:.2} ms rate={:.2} MiB/s requests={}",
            first[first.len() / 2].as_secs_f64() * 1000.,
            secs * 1000.,
            size as f64 / MIB as f64 / secs,
            requests.load(Ordering::Relaxed)
        );
        server.abort();
        if let Some(redirect) = redirect {
            redirect.abort();
        }
    }
}
