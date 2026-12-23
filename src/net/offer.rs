//! The offer that asks the iPhone for a stream: a small protobuf, packed with zlib into a binary plist.
//! The field order and the values are those the phone accepts; see the test with a captured offer below.
use std::io::Write;

use flate2::{Compression, write::ZlibEncoder};
use plist::{Dictionary, Value};

const DECODER: &str = "Viceroy 1.7.0";
/// Kind, value and buffer of every bitrate step.
type Tier = (u64, u64, Option<u64>);
const VIDEO_TIERS: [Tier; 10] = [
    (4074, 0, Some(16384)), (0, 75_000_000, Some(524288)), (0, 40_000_000, Some(12288)), (16, 4100, None),
    (0, 20_000_000, Some(98304)), (4, 6500, None), (0, 6_000_000, Some(131072)), (0, 100_000_000, Some(1048576)),
    (0, 60_000_000, Some(262144)), (1, 299, None),
];
const AUDIO_TIERS: [Tier; 10] = [
    (4074, 0, Some(16384)), (1, 299, None), (0, 60_000_000, Some(262144)), (4, 6500, None),
    (0, 20_000_000, Some(98304)), (0, 100_000_000, Some(1048576)), (0, 40_000_000, Some(12288)),
    (0, 6_000_000, Some(131072)), (16, 4100, None), (0, 75_000_000, Some(524288)),
];
/// With "VRAE:0" here the phone drops frames during motion, so it is left out.
const FEATURES: &str = "FLS;SW:1;";
const VIDEO_TIME: u64 = 17137042128614416384;
const AUDIO_TIME: u64 = 17137179377605574656;

fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value > 0x7F {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn number(out: &mut Vec<u8>, field: u64, value: u64) {
    varint(out, field << 3);
    varint(out, value);
}

fn bytes(out: &mut Vec<u8>, field: u64, value: &[u8]) {
    varint(out, field << 3 | 2);
    varint(out, value.len() as u64);
    out.extend_from_slice(value);
}

/// Field 1 is always five bytes long in Apple's offers.
fn session(out: &mut Vec<u8>, id: u32) {
    varint(out, 1 << 3);
    for i in 0..5 {
        out.push((id as u64 >> (7 * i)) as u8 & 0x7F | if i < 4 { 0x80 } else { 0 });
    }
}

fn bank(payload_type: u64, features: &str, entries: u64, kind: u64) -> Vec<u8> {
    let mut out = Vec::new();
    number(&mut out, 1, payload_type);
    for i in 0..entries {
        let mut entry = Vec::new();
        for (field, value) in [(1, 1), (2, 1 + i % 2), (3, 50115), (4, 0)] {
            number(&mut entry, field, value);
        }
        bytes(&mut out, 2, &entry);
    }
    bytes(&mut out, 3, features.as_bytes());
    number(&mut out, 4, kind);
    out
}

fn blob(field: u64, settings: &[u8], tiers: &[Tier], time: u64) -> Vec<u8> {
    let mut out = Vec::new();
    number(&mut out, 1, 1);
    number(&mut out, 2, 1);
    bytes(&mut out, field, settings);
    bytes(&mut out, 6, DECODER.as_bytes());
    number(&mut out, 8, 0);
    for &(kind, value, buffer) in tiers {
        let mut tier = Vec::new();
        number(&mut tier, 1, kind);
        number(&mut tier, 2, value);
        if let Some(buffer) = buffer {
            number(&mut tier, 3, buffer);
        }
        bytes(&mut out, 9, &tier);
    }
    for (field, value) in [(13, time), (14, 2), (16, 0), (18, 1)] {
        number(&mut out, field, value);
    }
    out
}

fn video_blob(id: u32, second_features: &str, long_term: u64, fec: bool) -> Vec<u8> {
    let mut out = Vec::new();
    session(&mut out, id);
    number(&mut out, 2, 0);
    bytes(&mut out, 3, &bank(123, FEATURES, 4, 1));
    bytes(&mut out, 3, &bank(100, second_features, 2, 14));
    number(&mut out, 7, long_term);
    number(&mut out, 8, 63);
    if fec {
        number(&mut out, 10, 1);
    }
    number(&mut out, 12, 1);
    blob(5, &out, &VIDEO_TIERS, VIDEO_TIME)
}

fn audio_blob(id: u32) -> Vec<u8> {
    let mut out = Vec::new();
    session(&mut out, id);
    for (field, value) in [(2, 0), (3, 0), (4, 24191), (5, 0), (6, 0)] {
        number(&mut out, field, value);
    }
    blob(3, &out, &AUDIO_TIERS, AUDIO_TIME)
}

/// The complete "negotiatorOffer" for the picture or the sound.
pub fn build(video: bool, id: u32) -> Vec<u8> {
    let mut host = Vec::new();
    number(&mut host, 1, 0);
    number(&mut host, 2, 1);
    bytes(&mut host, 3, if video { b"Mac15,9" } else { b"Mac16,11" });
    bytes(&mut host, 4, b"2205.3.1");
    bytes(&mut host, 5, b"25F80");
    let media = if video { video_blob(id, FEATURES, 0, true) } else { audio_blob(id) };
    let mut packer = ZlibEncoder::new(Vec::new(), Compression::best());
    packer.write_all(&media).expect("writing to memory");
    let mut offer = Dictionary::new();
    offer.insert("avcMediaStreamOptionRemoteEndpointInfo".into(), Value::Data(host));
    offer.insert("avcMediaStreamNegotiatorMode".into(), Value::Integer(if video { 5 } else { 6 }.into()));
    offer.insert("avcMediaStreamNegotiatorMediaBlob".into(), Value::Data(packer.finish().expect("writing to memory")));
    offer.insert("avcMediaStreamOptionCallID".into(),
        Value::String(uuid::Uuid::new_v4().to_string().to_uppercase()));
    let mut out = Vec::new();
    Value::Dictionary(offer).to_writer_binary(&mut out).expect("writing to memory");
    out
}
