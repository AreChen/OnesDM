//! Preflight a finite, single-track WebM audio file before local remuxing.
//! Parse only the EBML header and track metadata. Skip whole media clusters.
use std::io::{Read, Seek};

use tokio_util::sync::CancellationToken;

use crate::{Error, Result};

pub(super) const EBML: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];
const SEGMENT: u32 = 0x1853_8067;
const TRACKS: u32 = 0x1654_ae6b;
const CLUSTER: u32 = 0x1f43_b675;

// EBML IDs retain the width marker. Sizes drop it, and an all-ones
// payload denotes an unknown size (unsuitable for this complete-file path).
fn vint(reader: &mut impl Read, left: &mut u64, id: bool) -> Result<u64> {
    let mut bytes = [0u8; 8];
    let mut first = [0u8; 1];
    if *left == 0 {
        return Err(Error::Dash);
    }
    reader.read_exact(&mut first)?;
    let width = first[0].leading_zeros() as usize + 1;
    if width > 8 || (id && width > 4) || width as u64 > *left {
        return Err(Error::Dash);
    }
    *left -= width as u64;
    bytes[8 - width] = first[0];
    reader.read_exact(&mut bytes[9 - width..])?;
    let value = u64::from_be_bytes(bytes);
    if id {
        return Ok(value);
    }
    let mask = (1u64 << (7 * width)) - 1;
    let size = value & mask;
    if size == mask || size > *left {
        return Err(Error::Dash);
    }
    Ok(size)
}

fn element(reader: &mut impl Read, left: &mut u64) -> Result<(u32, u64)> {
    let id = vint(reader, left, true)? as u32;
    let size = vint(reader, left, false)?;
    *left -= size;
    Ok((id, size))
}

fn child<'a>(bytes: &mut &'a [u8]) -> Result<(u32, &'a [u8])> {
    let mut left = bytes.len() as u64;
    let (id, size) = element(bytes, &mut left)?;
    let (data, rest) = bytes.split_at(size as usize);
    *bytes = rest;
    Ok((id, data))
}

fn check_tracks(mut bytes: &[u8]) -> Result<()> {
    let mut entry = None;
    while !bytes.is_empty() {
        let (id, data) = child(&mut bytes)?;
        if id == 0xae && entry.replace(data).is_some() {
            return Err(Error::DashUnsupported);
        }
    }
    let mut track = entry.ok_or(Error::Dash)?;
    let (mut audio, mut codec) = (false, false);
    while !track.is_empty() {
        let (id, data) = child(&mut track)?;
        match id {
            0x6d80 => return Err(Error::DashDrmUnsupported), // ContentEncodings
            0x83 if !audio && data == [2] => audio = true,   // TrackType
            0x86 if !codec && matches!(data, b"A_OPUS" | b"A_VORBIS") => codec = true,
            0x83 | 0x86 => return Err(Error::DashUnsupported),
            _ => {}
        }
    }
    if !audio || !codec {
        return Err(Error::Dash);
    }
    Ok(())
}

pub(super) fn validate_audio(
    reader: &mut (impl Read + Seek),
    mut left: u64,
    cancel: &CancellationToken,
) -> Result<()> {
    let (id, size) = element(reader, &mut left)?;
    if id.to_be_bytes() != EBML || size > 4096 {
        return Err(Error::Dash);
    }
    let mut header = vec![0; size as usize];
    reader.read_exact(&mut header)?;
    let mut bytes = header.as_slice();
    let mut webm = false;
    while !bytes.is_empty() {
        let (id, data) = child(&mut bytes)?;
        if id == 0x4282 {
            if webm || data != b"webm" {
                return Err(Error::DashUnsupported);
            }
            webm = true;
        }
    }
    let (id, mut remaining) = element(reader, &mut left)?;
    if !webm || id != SEGMENT || left != 0 {
        return Err(Error::Dash);
    }
    let (mut tracks, mut media) = (false, false);
    for _ in 0..262_144 {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if remaining == 0 {
            return if media { Ok(()) } else { Err(Error::Dash) };
        }
        let (id, size) = element(reader, &mut remaining)?;
        match id {
            TRACKS if !tracks && size <= 1024 * 1024 => {
                let mut data = vec![0; size as usize];
                reader.read_exact(&mut data)?;
                check_tracks(&data)?;
                tracks = true;
                continue;
            }
            CLUSTER if tracks && size > 0 => media = true,
            TRACKS | CLUSTER | SEGMENT => return Err(Error::Dash),
            _ => {}
        }
        reader.seek_relative(size as i64)?;
    }
    Err(Error::Dash)
}
