use std::{
    fs::File,
    io::{Cursor, Write},
    sync::Arc,
};

use ndm_core::plugins::PluginRegistry;
use ndm_core::{Store, TaskId, TaskOptions, TaskState};
use ndm_host::{Host, MAX_MESSAGE_BYTES, read_frame, write_frame};
use serde_json::{Value, json};

fn request(id: TaskId) -> Value {
    json!({"type":"prepare", "id":id.to_string(), "task":{
        "url":"https://example.test/file.zip", "source_url":"https://page.test/",
        "suggested_filename":"file.zip", "expected_size":123,
        "headers":{"cookie":"session=private", "authorization":"Bearer private"}
    }})
}

#[test]
fn browser_padding_is_normalized_without_rewriting_the_download_address() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("tasks.db")).unwrap());
    let host = Host::new(store.clone(), dir.path().join("downloads"));
    for (source, suggestion, expected) in [
        ("get", "E388.180204++++++++++.mkv", "E388.180204 .mkv"),
        ("get", "C++.zip", "C++.zip"),
        ("get", "a+b.txt", "a+b.txt"),
        ("a%2B%2B%2B%2B.txt", "a++++.txt", "a++++.txt"),
    ] {
        let id = TaskId::new_v4();
        let mut msg = request(id);
        let url = format!("https://example.test/{source}");
        msg["task"]["url"] = url.clone().into();
        msg["task"]["suggested_filename"] = suggestion.into();
        assert_eq!(host.handle(msg)["ok"], true);
        let task = store.get(id).unwrap().unwrap();
        assert_eq!(task.request.url, url);
        assert_eq!(task.request.suggested_filename.as_deref(), Some(expected));
    }
}

#[test]
fn browser_route_placeholders_allow_a_model_filename_and_keep_custom_names() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("tasks.db")).unwrap());
    let host = Host::new(store.clone(), dir.path().join("downloads"));
    for (suggestion, expected) in [("repo", None), ("chosen-name", Some("chosen-name"))] {
        let id = TaskId::new_v4();
        let mut msg = request(id);
        msg["task"]["url"] =
            "https://www.modelscope.cn/api/v1/models/X/Y/repo?FilePath=vae%2Fmodel.bin".into();
        msg["task"]["suggested_filename"] = suggestion.into();
        assert_eq!(host.handle(msg)["ok"], true);
        assert_eq!(
            store
                .get(id)
                .unwrap()
                .unwrap()
                .request
                .suggested_filename
                .as_deref(),
            expected
        );
    }
}

fn install_page_fixture(profile: &std::path::Path) {
    let package = profile.join("page.zip");
    let mut archive = zip::ZipWriter::new(File::create(&package).unwrap());
    let file = zip::write::SimpleFileOptions::default();
    let engine = format!("page-engine{}", std::env::consts::EXE_SUFFIX);
    archive.start_file("plugin.json", file).unwrap();
    serde_json::to_writer(
        &mut archive,
        &json!({
            "schema": 1, "id": "page-fixture", "version": "0.2.0",
            "name": {"en":"Page fixture","zh":"网页插件"}, "description": {"en":"A fixture"},
            "engine": engine, "engine_protocol": 1, "limits": {"active_tasks": 1},
            "inputs": [{"schemes":["https"],"hosts":["video.test"]}],
            "manual_inputs": [{"schemes":["http"],"hosts":["media.test"]}],
            "options": [{"key":"subtitles","kind":"choice","label":{"en":"Subtitles"},
                "default":"off","choices":[
                    {"value":"off","label":{"en":"Off"}},
                    {"value":"manual","label":{"en":"Uploaded"}}
                ]}],
            "capabilities": {"browser_page": true}
        }),
    )
    .unwrap();
    archive.start_file(&engine, file).unwrap();
    archive.write_all(b"fixture").unwrap();
    archive.finish().unwrap();
    PluginRegistry::new(profile).import(&package).unwrap();
}

#[test]
fn browser_tasks_keep_the_preferences_saved_at_handoff() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path();
    let store = Arc::new(Store::open(&profile.join("tasks.db")).unwrap());
    install_page_fixture(profile);
    let registry = PluginRegistry::new(profile);
    let plugin = registry.get("page-fixture").unwrap().unwrap();
    let host = Host::new(store.clone(), profile.join("downloads"));
    let prepare = |id: TaskId| {
        let reply = host.handle(json!({"type":"prepare","id":id,"task":{
            "url":"https://video.test/watch","plugin":"page-fixture"
        }}));
        assert_eq!(reply["state"], "prepared");
        let TaskOptions::Plugin(options) = store.get(id).unwrap().unwrap().options else {
            panic!("expected a page plugin");
        };
        options.values["subtitles"].clone()
    };
    let initial = TaskId::new_v4();
    assert_eq!(prepare(initial), "off");
    registry
        .save_option_defaults(
            &plugin,
            serde_json::Map::from_iter([("subtitles".into(), "manual".into())]),
        )
        .unwrap();
    assert_eq!(prepare(initial), "off");
    assert_eq!(prepare(TaskId::new_v4()), "manual");
}

#[test]
fn browser_context_exposes_versions_and_requires_an_eligible_page_engine() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path();
    let store = Arc::new(Store::open(&profile.join("tasks.db")).unwrap());
    install_page_fixture(profile);
    let host = Host::new(store.clone(), profile.join("downloads"));

    let page = "http://media.test/watch";
    let context = host.handle(json!({"type":"browser_context","page_url":page}));
    assert_eq!(context["media_merge"], true);
    assert_eq!(context["desktop_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        context["plugins"],
        json!([{
            "id":"page-fixture", "name":{"en":"Page fixture","zh":"网页插件"}, "version":"0.2.0", "page":true
        }])
    );
    let id = TaskId::new_v4();
    let handoff = json!({"type":"prepare","id":id,"task":{
        "url":page,"plugin":"page-fixture",
        "headers":{"cookie":"session=fixture","user-agent":"Browser fixture"}
    }});
    assert_eq!(host.handle(handoff.clone())["state"], "prepared");
    assert_eq!(host.handle(handoff)["state"], "prepared");
    let task = store.get(id).unwrap().unwrap();
    assert_eq!(task.request.headers["cookie"], "session=fixture");
    assert!(matches!(
        task.options,
        TaskOptions::Plugin(options) if options.id == "page-fixture"
    ));
    let other = "http://example.test/watch";
    assert_eq!(
        host.handle(json!({"type":"browser_context","page_url":other}))["plugins"][0]["page"],
        false
    );
    assert_eq!(host.handle(json!({"type":"prepare","id":TaskId::new_v4(),"task":{"url":other,"plugin":"page-fixture"}}))["error"], "plugin_unavailable");
}

#[test]
fn browser_page_cookies_keep_their_domain_and_reject_unrelated_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path();
    let store = Arc::new(Store::open(&profile.join("tasks.db")).unwrap());
    install_page_fixture(profile);
    let host = Host::new(store.clone(), profile.join("downloads"));
    let cookie = json!({"name":"session","value":"fixture","domain":".video.test",
        "path":"/","secure":true,"host_only":false,"http_only":true,"expires":null});
    let id = TaskId::new_v4();
    let task = json!({"url":"https://video.test/watch","plugin":"page-fixture",
        "cookies":[cookie],"headers":{"user-agent":"Browser fixture"}});
    assert_eq!(
        host.handle(json!({"type":"prepare","id":id,"task":task}))["ok"],
        true
    );
    let stored = store.get(id).unwrap().unwrap();
    let TaskOptions::Plugin(options) = stored.options else {
        panic!("expected a plugin task");
    };
    assert_eq!(options.browser_cookies.len(), 1);
    assert_eq!(options.browser_cookies[0].domain, ".video.test");

    let mut invalid = task.clone();
    invalid["cookies"][0]["domain"] = ".unrelated.test".into();
    assert_eq!(
        host.handle(json!({"type":"prepare","id":TaskId::new_v4(),"task":invalid}))["error"],
        "invalid_request"
    );
    let mut invalid = task;
    invalid["headers"]["cookie"] = "session=fixture".into();
    assert_eq!(
        host.handle(json!({"type":"prepare","id":TaskId::new_v4(),"task":invalid}))["error"],
        "invalid_request"
    );
}

#[test]
fn browser_merge_prepares_one_validated_task_without_shared_headers() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&directory.path().join("tasks.db")).unwrap());
    let host = Host::new(store.clone(), directory.path().to_owned());
    let id = TaskId::new_v4();
    let first = "https://cdn.test/part1.ts";
    let task = json!({"url":first,"source_url":"https://page.test/watch",
        "suggested_filename":"My film.mp4",
        "browser_tracks":{"video":[first,"https://cdn.test/part2.ts"],"audio":[],"transport_stream":true}});
    let prepare =
        |id, task: &serde_json::Value| host.handle(json!({"type":"prepare","id":id,"task":task}));
    assert_eq!(prepare(id, &task)["state"], "prepared");
    assert_eq!(prepare(id, &task)["state"], "prepared");
    let stored = store.get(id).unwrap().unwrap();
    assert_eq!(
        stored.request.suggested_filename.as_deref(),
        Some("My film.mp4")
    );
    assert!(stored.request.headers.is_empty());
    assert!(
        matches!(stored.options, TaskOptions::Dash(ref options) if options.browser_tracks.is_some())
    );
    for other in [
        first,
        "file:///part2.ts",
        "https://other.test/part2.ts",
        "https://cdn.test/part3.ts",
        "https://cdn.test/part2.ts?range=0-20",
        "https://cdn.test/different2.ts",
    ] {
        let mut invalid = task.clone();
        invalid["browser_tracks"]["video"][1] = json!(other);
        assert_eq!(
            prepare(TaskId::new_v4(), &invalid)["error"],
            "invalid_request"
        );
    }
    for (key, value) in [
        ("plugin", json!("page")),
        ("headers", json!({"cookie":"fixture"})),
        ("url", json!("https://other.test/part1.ts")),
        ("expected_size", json!(20)),
    ] {
        let mut invalid = task.clone();
        invalid[key] = value;
        assert_eq!(
            prepare(TaskId::new_v4(), &invalid)["error"],
            "invalid_request"
        );
    }
}

#[test]
fn browser_resolved_files_do_not_go_back_to_a_matching_page_engine() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path();
    let store = Arc::new(Store::open(&profile.join("tasks.db")).unwrap());
    install_page_fixture(profile);
    let host = Host::new(store.clone(), profile.join("downloads"));
    for (path, mime, name, route) in [
        ("watch", "text/html", None, "page"),
        ("export?id=1", "Video/MP4; codecs=avc1", None, "http"),
        ("stream", "audio/mpeg", None, "http"),
        ("poster", "image/webp", None, "http"),
        ("get", "application/octet-stream", Some("clip.MOV"), "http"),
        ("file.mp4?dl=1", "", None, "http"),
        ("master.m3u8", "application/octet-stream", None, "hls"),
        ("media", "audio/x-mpegurl", None, "hls"),
        ("live", "application/mpegurl", None, "hls"),
        ("audio-stream", "audio/vnd.apple.mpegurl", None, "hls"),
        ("manifest.mpd", "", None, "dash"),
        ("presentation", "application/dash+xml", None, "dash"),
    ] {
        let id = TaskId::new_v4();
        let msg = json!({"type":"prepare","id":id,"task":{
            "url":format!("https://video.test/{path}"),"media_type":mime,
            "suggested_filename":name,"expected_size":4242
        }});
        assert_eq!(host.handle(msg.clone())["state"], "prepared");
        assert_eq!(host.handle(msg)["state"], "prepared");
        let task = store.get(id).unwrap().unwrap();
        let engine = match task.options {
            TaskOptions::Plugin(_) => "page",
            TaskOptions::AutoHttp => "http",
            TaskOptions::Hls(_) => "hls",
            TaskOptions::Dash(_) => "dash",
            _ => panic!("unexpected route for {path}"),
        };
        assert_eq!(engine, route, "{path}");
        assert_eq!(
            task.request.expected_size.is_none(),
            matches!(route, "hls" | "dash")
        );
    }
}

#[test]
fn changing_default_directory_keeps_existing_handoffs_idempotent() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&directory.path().join("tasks.db")).unwrap());
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    let id = TaskId::new_v4();
    assert_eq!(
        Host::new(store.clone(), first.clone()).handle(request(id))["ok"],
        true
    );
    let host = Host::new(store.clone(), second.clone());
    assert_eq!(host.handle(request(id))["ok"], true);
    assert_eq!(store.get(id).unwrap().unwrap().request.destination, first);
    let new_id = TaskId::new_v4();
    assert_eq!(host.handle(request(new_id))["ok"], true);
    assert_eq!(
        store.get(new_id).unwrap().unwrap().request.destination,
        second
    );
    let mut conflict = request(id);
    conflict["task"]["url"] = json!("https://example.test/other-file.zip");
    assert_eq!(host.handle(conflict)["ok"], false);
}

#[test]
fn native_frames_are_little_endian_and_bounded() {
    let payload = br#"{"type":"status"}"#;
    let mut framed = Vec::new();
    write_frame(&mut framed, payload).unwrap();
    assert_eq!(&framed[..4], &(payload.len() as u32).to_le_bytes());
    assert_eq!(
        read_frame(&mut Cursor::new(framed)).unwrap().unwrap(),
        payload
    );
    assert!(
        read_frame(&mut Cursor::new(
            ((MAX_MESSAGE_BYTES + 1) as u32).to_le_bytes()
        ))
        .is_err()
    );
    assert!(read_frame(&mut Cursor::new([3, 0, 0, 0, b'{'])).is_err());
    assert!(
        read_frame(&mut Cursor::new(Vec::<u8>::new()))
            .unwrap()
            .is_none()
    );
}

#[test]
fn prepare_is_durable_idempotent_and_does_not_start_until_commit() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("tasks.db");
    let id = TaskId::new_v4();
    let host = Host::new(
        Arc::new(Store::open(&db).unwrap()),
        dir.path().join("downloads"),
    );
    assert_eq!(host.handle(request(id))["state"], "prepared");
    assert_eq!(host.handle(request(id))["state"], "prepared");
    drop(host);
    let reopened = Arc::new(Store::open(&db).unwrap());
    assert_eq!(
        reopened.get(id).unwrap().unwrap().state,
        TaskState::Prepared
    );
    assert!(reopened.progress_window_requests().unwrap().is_empty());
    let host = Host::new(reopened.clone(), dir.path().join("downloads"));
    assert_eq!(
        host.handle(json!({"type":"commit","id":id.to_string()}))["state"],
        "queued"
    );
    assert_eq!(reopened.progress_window_requests().unwrap(), [(id, true)]);
    assert!(!reopened.automatic_progress_window(id).unwrap());
    reopened.finish_progress_window_request(id, true).unwrap();
    assert_eq!(
        host.handle(json!({"type":"commit","id":id.to_string()}))["state"],
        "queued"
    );
    assert!(reopened.progress_window_requests().unwrap().is_empty());
    assert_eq!(reopened.get(id).unwrap().unwrap().state, TaskState::Queued);
}

#[test]
fn hls_mime_selects_media_processing_without_treating_playlist_size_as_video_size() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("tasks.db")).unwrap());
    let host = Host::new(store.clone(), dir.path().join("downloads"));
    let id = TaskId::new_v4();
    let mut message = request(id);
    message["task"]["url"] = "https://example.test/playlist?id=4".into();
    message["task"]["media_type"] = "application/vnd.apple.mpegurl".into();
    assert_eq!(host.handle(message)["ok"], true);
    let task = store.get(id).unwrap().unwrap();
    assert!(matches!(task.options, TaskOptions::Hls(_)));
    assert_eq!(task.request.expected_size, None);
}

#[test]
fn dash_mime_selects_media_processing_without_treating_manifest_size_as_video_size() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("tasks.db")).unwrap());
    let host = Host::new(store.clone(), dir.path().join("downloads"));
    let id = TaskId::new_v4();
    let mut message = request(id);
    message["task"]["url"] = "https://example.test/manifest?id=4".into();
    message["task"]["media_type"] = "application/dash+xml; charset=UTF-8".into();
    assert_eq!(host.handle(message)["ok"], true);
    let task = store.get(id).unwrap().unwrap();
    assert!(
        serde_json::to_value(task.options)
            .unwrap()
            .get("Dash")
            .is_some()
    );
    assert_eq!(task.request.expected_size, None);
}

#[test]
fn conflict_abort_and_invalid_messages_do_not_start_downloads() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("tasks.db")).unwrap());
    let host = Host::new(store.clone(), dir.path().join("downloads"));
    let id = TaskId::new_v4();
    assert_eq!(host.handle(request(id))["ok"], true);
    let mut conflict = request(id);
    conflict["task"]["url"] = "https://different.test/file".into();
    assert_eq!(host.handle(conflict)["ok"], false);
    assert_eq!(store.get(id).unwrap().unwrap().state, TaskState::Prepared);
    assert_eq!(
        host.handle(json!({"type":"abort","id":id.to_string()}))["ok"],
        true
    );
    assert!(store.get(id).unwrap().is_none());
    assert_eq!(
        host.handle(json!({"type":"commit","id":id.to_string()}))["ok"],
        false
    );
    for invalid in [
        json!({"type":"prepare","id":"not-a-uuid","task":{}}),
        json!({"type":"commit","id":id.to_string(),"extra":true}),
    ] {
        assert_eq!(host.handle(invalid)["ok"], false);
    }
}

#[test]
fn invalid_urls_and_headers_are_rejected_without_echoing_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("tasks.db")).unwrap());
    let host = Host::new(store.clone(), dir.path().join("downloads"));
    let id = TaskId::new_v4();
    for (key, value) in [
        ("url", "file:///C:/private"),
        ("url", "https://user:password@example.test/file"),
        ("url", "javascript:alert(1)"),
    ] {
        let mut invalid = request(id);
        invalid["task"][key] = value.into();
        assert_eq!(host.handle(invalid)["ok"], false);
    }
    let mut invalid = request(id);
    invalid["task"]["headers"]["x-evil"] = "secret".into();
    let reply = host.handle(invalid);
    assert_eq!(reply["ok"], false);
    assert!(!reply.to_string().contains("secret"));
    assert!(store.get(id).unwrap().is_none());
}
#[test]
fn manifest_contains_only_validated_origins_and_preserves_unicode_paths() {
    let dir = tempfile::tempdir().unwrap();
    let host = dir.path().join("下载器").join("ndm-host.exe");
    let id = "caegebfdojcdlkkiaiokeoadefdooamd";
    let manifest = ndm_host::native_manifest("com.ndmnext.host", &host, &[id.into()]).unwrap();
    let text = serde_json::to_string(&manifest).unwrap();
    let decoded: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded["path"], host.to_str().unwrap());
    assert_eq!(
        decoded["allowed_origins"][0],
        format!("chrome-extension://{id}/")
    );
    assert!(ndm_host::native_manifest("com.ndmnext.host", &host, &["*".into()]).is_err());
    assert!(ndm_host::native_manifest("invalid-name", &host, &[id.into()]).is_err());
    assert!(
        ndm_host::native_manifest(
            "com.ndmnext.host",
            std::path::Path::new("relative.exe"),
            &[id.into()]
        )
        .is_err()
    );
}
