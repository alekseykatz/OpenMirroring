//! Picture and sound packets: reading RTP, putting HEVC frames together, answering with RTCP.

pub struct Packet<'a> {
    pub marker: bool,
    pub sequence: u16,
    pub timestamp: u32,
    pub payload: &'a [u8],
}

/// None for anything that is not picture or sound, such as the phone's RTCP reports.
pub fn parse(data: &[u8]) -> Option<Packet<'_>> {
    if data.len() < 12 || (64..=95).contains(&(data[1] & 0x7F)) {
        return None;
    }
    let mut start = 12 + (data[0] & 0x0F) as usize * 4;
    if data[0] & 0x10 != 0 {
        let words = data.get(start + 2..start + 4).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
        start += 4 + words * 4;
    }
    Some(Packet {
        marker: data[1] & 0x80 != 0,
        sequence: u16::from_be_bytes([data[2], data[3]]),
        timestamp: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
        payload: data.get(start..).unwrap_or(&[]),
    })
}

/// The highest sequence number with the count of its wraps in the upper half.
pub fn extend(highest: u32, sequence: u16) -> u32 {
    // A late packet from before the wrap is not a step forward.
    match sequence.wrapping_sub(highest as u16) {
        _ if highest == 0 => sequence as u32,
        step if step < 0x8000 => highest.wrapping_add(step as u32),
        _ => highest,
    }
}

/// Receiver report with a source description. Without one every second the phone ends the stream.
pub fn report(ours: u32, theirs: u32, highest: u32) -> Vec<u8> {
    let mut out = vec![0x81, 0xC9, 0, 7];
    for word in [ours, theirs, 0, highest, 0, 0, 0] {
        out.extend(word.to_be_bytes());
    }
    out.extend([0x81, 0xCA, 0, 2]);
    out.extend(ours.to_be_bytes());
    out.extend([1, 0, 0, 0]);
    out
}

/// Asks the phone for a complete picture.
pub fn picture_loss(ours: u32, theirs: u32) -> Vec<u8> {
    let mut out = vec![0x81, 0xCE, 0, 2];
    out.extend(ours.to_be_bytes());
    out.extend(theirs.to_be_bytes());
    out
}

const TRAILER: [u8; 14] = [0x04, 0xF0, 0x0A, 0xC0, 0, 0, 3, 0, 0, 4, 0xEC, 0x0A, 0xB0, 0x03];

fn without_trailer(nal: &[u8]) -> &[u8] {
    nal.strip_suffix(&TRAILER).unwrap_or(nal)
}

fn kind(nal: &[u8]) -> u8 {
    nal[0] >> 1 & 0x3F
}

/// One complete HEVC picture, every part with its length in four bytes in front.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub key: bool,
    pub data: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum Assembled {
    Nothing,
    Picture(Picture),
    /// A packet was missing: wait for the next key picture.
    Damaged,
}

/// Puts the packets of the picture together (RFC 7798).
#[derive(Default)]
pub struct Assembler {
    fragment: Vec<u8>,
    data: Vec<u8>,
    key: bool,
    damaged: bool,
    last: Option<u16>,
    sets: [Vec<u8>; 3],
}

impl Assembler {
    fn add(&mut self, nal: &[u8]) {
        if nal.is_empty() {
            return;
        }
        match kind(nal) {
            k @ 32..=34 => {
                let slot = &mut self.sets[k as usize - 32];
                slot.clear();
                slot.extend_from_slice(nal);
            }
            19..=21 => self.key = true,
            _ => {}
        }
        self.data.extend((nal.len() as u32).to_be_bytes());
        self.data.extend_from_slice(nal);
    }

    fn unpack(&mut self, payload: &[u8]) {
        if payload.len() < 3 {
            return;
        }
        match kind(payload) {
            48 => {
                let mut rest = &payload[2..];
                while rest.len() >= 2 {
                    let size = u16::from_be_bytes([rest[0], rest[1]]) as usize;
                    let end = (2 + size).min(rest.len());
                    let (nal, tail) = (&rest[2..end], &rest[end..]);
                    self.add(nal);
                    rest = tail;
                }
            }
            49 => {
                let header = payload[2];
                if header & 0x80 != 0 {
                    self.fragment.clear();
                    self.fragment.extend([payload[0] & 0x81 | (header & 0x3F) << 1, payload[1]]);
                }
                self.fragment.extend_from_slice(&payload[3..]);
                if header & 0x40 != 0 {
                    let whole = std::mem::take(&mut self.fragment);
                    self.add(without_trailer(&whole));
                }
            }
            _ => self.add(without_trailer(payload)),
        }
    }

    pub fn push(&mut self, packet: &Packet) -> Assembled {
        let ahead = self.last.map(|last| packet.sequence.wrapping_sub(last));
        if ahead.is_some_and(|step| step != 1) {
            self.fragment.clear();
            self.damaged = true;
        }
        if ahead.is_none_or(|step| step < 0x8000) {
            self.last = Some(packet.sequence);
        }
        self.unpack(packet.payload);
        if !packet.marker {
            return Assembled::Nothing;
        }
        let (key, damaged) = (std::mem::take(&mut self.key), std::mem::take(&mut self.damaged));
        let data = std::mem::take(&mut self.data);
        if damaged {
            Assembled::Damaged
        } else if data.is_empty() {
            Assembled::Nothing
        } else {
            Assembled::Picture(Picture { key, data })
        }
    }

    /// "hvcC": what the decoder must know before the first picture. None until the phone has sent it.
    pub fn description(&self) -> Option<Vec<u8>> {
        let [_, sps, _] = &self.sets;
        if self.sets.iter().any(Vec::is_empty) {
            return None;
        }
        let mut plain = Vec::with_capacity(16);
        let mut i = 2;
        while i < sps.len() && plain.len() < 13 {
            if sps[i..].starts_with(&[0, 0, 3]) {
                plain.extend([0, 0]);
                i += 3;
            } else {
                plain.push(sps[i]);
                i += 1;
            }
        }
        let level = plain.get(1..13)?;
        let mut out = vec![1];
        out.extend_from_slice(level);
        out.extend([0xF0, 0, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0B, 3]);
        for (kind, nal) in (32u8..).zip(&self.sets) {
            out.extend([kind, 0, 1]);
            out.extend((nal.len() as u16).to_be_bytes());
            out.extend_from_slice(nal);
        }
        Some(out)
    }
}
