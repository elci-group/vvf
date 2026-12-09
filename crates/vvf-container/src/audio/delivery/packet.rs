// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVFA-D version 0 packet layout.
//!
//! This is an experimental delivery encoding. It is not a VVFA version-1 file.
//! Every packet carries the predictor coefficients and the reset state it needs,
//! so a receiver can start at a packet boundary without the archival stream.
//!
//! Stream header, 40 bytes, little-endian:
//! magic `VVFD`, version, predictor, channel mode, quant mode, correction mode,
//! receiver class, source channels, delivery channels, anchor period, nominal
//! packet frames, bandwidth, flags, source rate, delivery rate, source frames,
//! packet count, quant shift, zone bits, group, decimation.
//!
//! Each packet is a u32 payload length followed by that payload. The payload
//! ends with the CRC-32 of the preceding payload bytes. Coefficients are i16.
//! Reset samples are i32. Correction sections are zigzag codes. They are
//! Rice-coded when that payload fits in the width-18 packing bound the Rice
//! decoder accepts. Otherwise the same codes are stored at a fixed width of
//! 18 bits, marked with tag 0xFF, so the sender and receiver stay in lockstep.

use super::super::rice;
use super::correction::{self, AnchorPoint, BlockOut};
use super::quantise::QuantSpec;
use super::{
    ChannelMode, CorrectionMode, PredictorMode, QuantMode, ReceiverClass, CLAMP, CODE_LIMIT,
    FLAG_APPROXIMATE, HEADER_BYTES, MAX_CHANNELS, MAX_ORDER, MAX_PACKETS, MAX_PACKET_BYTES,
    RICE_WIDTH,
};

#[derive(Clone, Debug)]
pub struct StreamHeader {
    pub predictor: PredictorMode,
    pub channel_mode: ChannelMode,
    pub quant_mode: QuantMode,
    pub correction: CorrectionMode,
    pub receiver: ReceiverClass,
    pub source_channels: u8,
    pub delivery_channels: u8,
    pub anchor_period: u16,
    pub packet_frames: u16,
    pub bandwidth_hz: u16,
    pub flags: u16,
    pub source_rate: u32,
    pub delivery_rate: u32,
    pub source_frames: u32,
    pub quant_shift: u8,
    pub zone_bits: u8,
    pub group: u8,
    pub decimation: u8,
    pub packet_count: u32,
}

#[derive(Clone, Debug)]
pub struct ViewPacket {
    pub sequence: u32,
    pub frames: u16,
    pub order: u8,
    pub lpc_shifts: Vec<u8>,
    pub specs: Vec<QuantSpec>,
    pub mode: CorrectionMode,
    pub coefs: Vec<Vec<i64>>,
    pub anchors: Vec<AnchorPoint>,
    pub codes: Vec<Vec<i64>>,
    pub gain: Vec<i16>,
    pub period: Vec<u16>,
    pub synthesised: bool,
}

pub struct EncodedStream {
    pub bytes: Vec<u8>,
    pub raw_sections: u64,
}

pub fn write_stream(
    header: &StreamHeader,
    blocks: &[BlockOut],
) -> Result<EncodedStream, &'static str> {
    if blocks.len() > MAX_PACKETS {
        return Err("delivery packet limit");
    }
    let mut out = Vec::new();
    write_header(&mut out, header, blocks.len() as u32)?;
    let mut raw_sections = 0u64;
    for (index, block) in blocks.iter().enumerate() {
        raw_sections += write_packet(&mut out, index as u32, header, block)?;
    }
    Ok(EncodedStream {
        bytes: out,
        raw_sections,
    })
}

pub fn read_stream(
    bytes: &[u8],
    max_bytes: usize,
    max_samples: usize,
) -> Result<(StreamHeader, Vec<ViewPacket>), &'static str> {
    if bytes.len() > max_bytes || bytes.len() < HEADER_BYTES {
        return Err("input byte limit");
    }
    let header = read_header(bytes)?;
    if header.flags & FLAG_APPROXIMATE == 0 {
        return Err("delivery output is not labeled approximate");
    }
    if usize::from(header.delivery_channels) > MAX_CHANNELS || header.delivery_channels == 0 {
        return Err("delivery channel limit");
    }
    if header.packet_count as usize > MAX_PACKETS {
        return Err("delivery packet limit");
    }
    let mut at = HEADER_BYTES;
    let mut packets = Vec::with_capacity(header.packet_count as usize);
    let mut samples = 0usize;
    for sequence in 0..header.packet_count {
        if at + 4 > bytes.len() {
            return Err("truncated delivery");
        }
        let payload_len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        if payload_len > MAX_PACKET_BYTES || at + payload_len > bytes.len() {
            return Err("delivery packet limit");
        }
        let payload = &bytes[at..at + payload_len];
        at += payload_len;
        let packet = read_packet(payload, sequence, &header)?;
        samples = samples
            .checked_add(usize::from(packet.frames) * usize::from(header.delivery_channels))
            .ok_or("sample count overflow")?;
        if samples > max_samples {
            return Err("stream resource limit");
        }
        packets.push(packet);
    }
    if at != bytes.len() {
        return Err("trailing delivery bytes");
    }
    Ok((header, packets))
}

fn write_header(
    out: &mut Vec<u8>,
    header: &StreamHeader,
    packets: u32,
) -> Result<(), &'static str> {
    out.extend_from_slice(b"VVFD");
    out.push(0);
    out.push(header.predictor as u8);
    out.push(header.channel_mode as u8);
    out.push(header.quant_mode as u8);
    out.push(header.correction as u8);
    out.push(header.receiver as u8);
    out.push(header.source_channels);
    out.push(header.delivery_channels);
    out.extend_from_slice(&header.anchor_period.to_le_bytes());
    out.extend_from_slice(&header.packet_frames.to_le_bytes());
    out.extend_from_slice(&header.bandwidth_hz.to_le_bytes());
    let flags = header.flags | FLAG_APPROXIMATE;
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&header.source_rate.to_le_bytes());
    out.extend_from_slice(&header.delivery_rate.to_le_bytes());
    out.extend_from_slice(&header.source_frames.to_le_bytes());
    out.extend_from_slice(&packets.to_le_bytes());
    out.push(header.quant_shift);
    out.push(header.zone_bits);
    out.push(header.group.max(1));
    out.push(header.decimation.max(1));
    if out.len() != HEADER_BYTES {
        return Err("delivery header geometry");
    }
    Ok(())
}

fn read_header(bytes: &[u8]) -> Result<StreamHeader, &'static str> {
    if &bytes[0..4] != b"VVFD" || bytes[4] != 0 {
        return Err("unsupported delivery version");
    }
    Ok(StreamHeader {
        predictor: PredictorMode::from_u8(bytes[5]).ok_or("unsupported delivery predictor")?,
        channel_mode: ChannelMode::from_u8(bytes[6]).ok_or("unsupported delivery channel mode")?,
        quant_mode: QuantMode::from_u8(bytes[7]).ok_or("unsupported delivery quantiser")?,
        correction: CorrectionMode::from_u8(bytes[8]).ok_or("unsupported delivery correction")?,
        receiver: ReceiverClass::from_u8(bytes[9]).ok_or("unsupported delivery receiver class")?,
        source_channels: bytes[10],
        delivery_channels: bytes[11],
        anchor_period: u16::from_le_bytes([bytes[12], bytes[13]]),
        packet_frames: u16::from_le_bytes([bytes[14], bytes[15]]),
        bandwidth_hz: u16::from_le_bytes([bytes[16], bytes[17]]),
        flags: u16::from_le_bytes([bytes[18], bytes[19]]),
        source_rate: u32::from_le_bytes(bytes[20..24].try_into().unwrap()),
        delivery_rate: u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
        source_frames: u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
        packet_count: u32::from_le_bytes(bytes[32..36].try_into().unwrap()),
        quant_shift: bytes[36],
        zone_bits: bytes[37],
        group: bytes[38].max(1),
        decimation: bytes[39].max(1),
    })
}

const F_COEFS: u16 = 1;
const F_ANCHORS: u16 = 2;
const F_BODY: u16 = 4;
const F_PARAM: u16 = 8;
const F_SYNTH: u16 = 16;

fn write_packet(
    out: &mut Vec<u8>,
    sequence: u32,
    header: &StreamHeader,
    block: &BlockOut,
) -> Result<u64, &'static str> {
    let frames = block
        .channels
        .first()
        .map(|channel| channel.samples.len())
        .unwrap_or(0);
    let order = block.coefs.first().map(Vec::len).unwrap_or(0);
    let lpc_shift = block.lpc_shifts.first().copied().unwrap_or(0);
    if frames > usize::from(u16::MAX) || order > MAX_ORDER {
        return Err("delivery packet geometry");
    }
    let channels = usize::from(header.delivery_channels);
    let mut payload = Vec::new();
    payload.extend_from_slice(&sequence.to_le_bytes());
    payload.extend_from_slice(&(frames as u16).to_le_bytes());
    let synthesised = block.channels.iter().any(|channel| channel.synthesised > 0);
    let mut flags = F_COEFS | F_ANCHORS | F_BODY;
    if block.mode == CorrectionMode::Parametric {
        flags |= F_PARAM | F_SYNTH;
    }
    if synthesised {
        flags |= F_SYNTH;
    }
    payload.extend_from_slice(&flags.to_le_bytes());
    payload.push(order as u8);
    payload.push(lpc_shift);
    payload.push(header.quant_shift);
    payload.push(
        block
            .high_shifts
            .first()
            .copied()
            .unwrap_or(header.quant_shift),
    );
    payload.push(header.group.max(1));
    payload.push(block.mode as u8);
    payload.push(header.quant_mode as u8);
    payload.push(header.zone_bits);
    if block.shifts.len() != channels || block.high_shifts.len() != channels {
        return Err("delivery quantiser geometry");
    }
    if block.lpc_shifts.len() != channels || block.coefs.len() != channels {
        return Err("delivery predictor geometry");
    }
    for index in 0..channels {
        payload.push(block.shifts[index]);
        payload.push(block.high_shifts[index]);
        payload.push(block.lpc_shifts[index]);
    }
    let coefs = &block.coefs;
    for channel in coefs {
        if channel.len() != order {
            return Err("delivery predictor geometry");
        }
        for &coef in channel {
            let stored = i16::try_from(coef).map_err(|_| "coefficient exceeds delivery width")?;
            payload.extend_from_slice(&stored.to_le_bytes());
        }
    }
    if block.anchors.len() > 128 {
        return Err("delivery packet limit");
    }
    payload.push(block.anchors.len() as u8);
    for anchor in &block.anchors {
        if anchor.at > usize::from(u16::MAX) || anchor.state.len() != channels {
            return Err("delivery reset geometry");
        }
        payload.extend_from_slice(&(anchor.at as u16).to_le_bytes());
        let width = order.max(1);
        for state in &anchor.state {
            if state.len() != width {
                return Err("delivery reset geometry");
            }
            for &sample in state {
                if !(-CLAMP..=CLAMP).contains(&sample) {
                    return Err("delivery reset range");
                }
                let stored = i32::try_from(sample).map_err(|_| "delivery reset range")?;
                payload.extend_from_slice(&stored.to_le_bytes());
            }
        }
    }
    if flags & F_PARAM != 0 {
        if block.gain.len() != channels || block.period.len() != channels {
            return Err("delivery excitation geometry");
        }
        for index in 0..channels {
            payload.extend_from_slice(&block.gain[index].to_le_bytes());
            payload.extend_from_slice(&block.period[index].to_le_bytes());
        }
    }
    let mut raw_sections = 0u64;
    for channel in &block.channels {
        if write_rice(&mut payload, &channel.codes)? {
            raw_sections += 1;
        }
    }
    let crc = crate::crc32(&payload);
    payload.extend_from_slice(&crc.to_le_bytes());
    if payload.len() > MAX_PACKET_BYTES {
        return Err("delivery packet limit");
    }
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    Ok(raw_sections)
}

fn read_packet(
    payload: &[u8],
    sequence: u32,
    header: &StreamHeader,
) -> Result<ViewPacket, &'static str> {
    if payload.len() < 4 + 16 {
        return Err("truncated delivery");
    }
    let (body, crc_bytes) = payload.split_at(payload.len() - 4);
    let expect = u32::from_le_bytes(crc_bytes.try_into().unwrap());
    if crate::crc32(body) != expect {
        return Err("delivery checksum mismatch");
    }
    if u32::from_le_bytes(body[0..4].try_into().unwrap()) != sequence {
        return Err("delivery sequence gap");
    }
    let frames = u16::from_le_bytes(body[4..6].try_into().unwrap());
    let flags = u16::from_le_bytes(body[6..8].try_into().unwrap());
    let order = usize::from(body[8]);
    let _prefix_lpc_shift = body[9];
    let group = usize::from(body[12].max(1));
    let mode = CorrectionMode::from_u8(body[13]).ok_or("unsupported delivery correction")?;
    let quant_mode = QuantMode::from_u8(body[14]).ok_or("unsupported delivery quantiser")?;
    let zone_bits = body[15];
    if order > MAX_ORDER || frames == 0 || usize::from(frames) > 4096 {
        return Err("delivery packet geometry");
    }
    let channels = usize::from(header.delivery_channels);
    let mut at = 16usize;
    let mut specs = Vec::with_capacity(channels);
    let mut lpc_shifts = Vec::with_capacity(channels);
    for _ in 0..channels {
        let quant_shift = *body.get(at).ok_or("truncated delivery")?;
        let high_shift = *body.get(at + 1).ok_or("truncated delivery")?;
        let channel_lpc_shift = *body.get(at + 2).ok_or("truncated delivery")?;
        at += 3;
        lpc_shifts.push(channel_lpc_shift);
        specs.push(QuantSpec {
            mode: quant_mode,
            shift: quant_shift,
            high_shift,
            zone_bits,
            group,
            noise_feedback: false,
        });
    }
    let mut coefs = Vec::with_capacity(channels);
    if flags & F_COEFS == 0 {
        return Err("delivery packet is missing its predictor");
    }
    for _ in 0..channels {
        let mut row = Vec::with_capacity(order);
        for _ in 0..order {
            let raw = read_array::<2>(body, &mut at)?;
            row.push(i64::from(i16::from_le_bytes(raw)));
        }
        coefs.push(row);
    }
    if flags & F_ANCHORS == 0 {
        return Err("delivery packet is missing its reset");
    }
    let count = *body.get(at).ok_or("truncated delivery")? as usize;
    at += 1;
    if count == 0 || count > 128 {
        return Err("delivery reset geometry");
    }
    let width = order.max(1);
    let mut anchors = Vec::with_capacity(count);
    let mut places = Vec::with_capacity(count);
    for _ in 0..count {
        let at_frame = u16::from_le_bytes(read_array::<2>(body, &mut at)?) as usize;
        if at_frame >= usize::from(frames) {
            return Err("delivery reset geometry");
        }
        let mut state = Vec::with_capacity(channels);
        for _ in 0..channels {
            let mut row = Vec::with_capacity(width);
            for _ in 0..width {
                let raw = i32::from_le_bytes(read_array::<4>(body, &mut at)?);
                if i64::from(raw).abs() > CLAMP {
                    return Err("delivery reset range");
                }
                row.push(i64::from(raw));
            }
            state.push(row);
        }
        places.push(at_frame);
        anchors.push(AnchorPoint {
            at: at_frame,
            state,
        });
    }
    if places.first().copied() != Some(0) {
        return Err("delivery packet is missing its reset");
    }
    let mut gain = vec![0i16; channels];
    let mut period = vec![0u16; channels];
    if flags & F_PARAM != 0 {
        for index in 0..channels {
            gain[index] = i16::from_le_bytes(read_array::<2>(body, &mut at)?);
            period[index] = u16::from_le_bytes(read_array::<2>(body, &mut at)?);
        }
    }
    let symbols = correction::expected_symbols(usize::from(frames), &places, mode, group);
    if symbols > 4096 {
        return Err("delivery correction limit");
    }
    let mut codes = Vec::with_capacity(channels);
    if flags & F_BODY == 0 {
        return Err("delivery packet is missing its corrections");
    }
    for _ in 0..channels {
        codes.push(read_rice(body, &mut at, symbols)?);
    }
    if at != body.len() {
        return Err("trailing delivery packet");
    }
    Ok(ViewPacket {
        sequence,
        frames,
        order: order as u8,
        lpc_shifts,
        specs,
        mode,
        coefs,
        anchors,
        codes,
        gain,
        period,
        synthesised: flags & F_SYNTH != 0,
    })
}

const RAW_TAG: u8 = 0xff;

/// Writes one correction section. Returns whether the codes were stored at a
/// fixed width because no Rice parameter fit inside the decoder's packing bound.
fn write_rice(out: &mut Vec<u8>, codes: &[i64]) -> Result<bool, &'static str> {
    if codes.is_empty() {
        out.extend_from_slice(&0u16.to_le_bytes());
        return Ok(false);
    }
    if codes.len() > 4096 {
        return Err("delivery correction limit");
    }
    let values: Vec<u64> = codes.iter().copied().map(zigzag).collect();
    if values.iter().any(|value| *value >= 1u64 << RICE_WIDTH) {
        return Err("correction code exceeds Rice width");
    }
    let max_bytes = (values.len() * usize::from(RICE_WIDTH)).div_ceil(8);
    if let Some((k, bytes)) = rice_within(&values, max_bytes) {
        write_section(out, k, &bytes)?;
        return Ok(false);
    }
    let raw = pack_fixed(&values, RICE_WIDTH);
    if raw.len() > max_bytes {
        return Err("correction code exceeds Rice width");
    }
    write_section(out, RAW_TAG, &raw)?;
    Ok(true)
}

fn rice_within(values: &[u64], max_bytes: usize) -> Option<(u8, Vec<u8>)> {
    if let Some((k, _)) = rice::cost(values, RICE_WIDTH, max_bytes.saturating_add(1)) {
        let bytes = rice::write(values, RICE_WIDTH, k);
        if bytes.len() <= max_bytes {
            return Some((k, bytes));
        }
    }
    let mut best: Option<(u8, Vec<u8>)> = None;
    for k in 0..RICE_WIDTH {
        let bytes = rice::write(values, RICE_WIDTH, k);
        let fits = match &best {
            Some((_, stored)) => bytes.len() < stored.len(),
            None => true,
        };
        if bytes.len() <= max_bytes && fits {
            best = Some((k, bytes));
        }
    }
    best
}

fn write_section(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) -> Result<(), &'static str> {
    let nbytes = 1 + bytes.len();
    if nbytes > usize::from(u16::MAX) {
        return Err("delivery packet limit");
    }
    out.extend_from_slice(&(nbytes as u16).to_le_bytes());
    out.push(tag);
    out.extend_from_slice(bytes);
    Ok(())
}

fn pack_fixed(values: &[u64], width: u8) -> Vec<u8> {
    let mut data = Vec::with_capacity((values.len() * usize::from(width)).div_ceil(8));
    let mut acc = 0u64;
    let mut bits = 0u8;
    let mask = (1u64 << width) - 1;
    for &value in values {
        acc |= (value & mask) << bits;
        bits += width;
        while bits >= 8 {
            data.push(acc as u8);
            acc >>= 8;
            bits -= 8;
        }
    }
    if bits > 0 {
        data.push(acc as u8);
    }
    data
}

fn unpack_fixed(data: &[u8], count: usize, width: u8) -> Result<Vec<u64>, &'static str> {
    let expect = (count * usize::from(width)).div_ceil(8);
    if width == 0 || data.len() != expect {
        return Err("invalid raw correction geometry");
    }
    let mut out = Vec::with_capacity(count);
    let mut acc = 0u64;
    let mut have = 0u8;
    let mut at = 0usize;
    let mask = (1u64 << width) - 1;
    for _ in 0..count {
        while have < width {
            let byte = *data.get(at).ok_or("truncated raw correction")?;
            acc |= u64::from(byte) << have;
            have += 8;
            at += 1;
        }
        out.push(acc & mask);
        acc >>= width;
        have -= width;
    }
    if at != data.len() || acc != 0 {
        return Err("noncanonical raw correction padding");
    }
    Ok(out)
}

fn read_rice(body: &[u8], at: &mut usize, count: usize) -> Result<Vec<i64>, &'static str> {
    let nbytes = u16::from_le_bytes(read_array::<2>(body, at)?) as usize;
    if count == 0 {
        if nbytes != 0 {
            return Err("delivery correction count");
        }
        return Ok(Vec::new());
    }
    if nbytes < 1 || *at + nbytes > body.len() {
        return Err("truncated delivery correction");
    }
    let section = &body[*at..*at + nbytes];
    *at += nbytes;
    let tag = section[0];
    let values = if tag == RAW_TAG {
        unpack_fixed(&section[1..], count, RICE_WIDTH)?
    } else {
        rice::decode(&section[1..], count, RICE_WIDTH, tag)?
    };
    values
        .into_iter()
        .map(|value| {
            let code = unzigzag(value);
            if code.abs() > CODE_LIMIT {
                Err("correction code exceeds Rice width")
            } else {
                Ok(code)
            }
        })
        .collect()
}

fn read_array<const N: usize>(body: &[u8], at: &mut usize) -> Result<[u8; N], &'static str> {
    let end = at.checked_add(N).ok_or("truncated delivery")?;
    let bytes = body.get(*at..end).ok_or("truncated delivery")?;
    *at = end;
    let mut out = [0u8; N];
    out.copy_from_slice(bytes);
    Ok(out)
}

fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

fn unzigzag(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

#[cfg(test)]
mod tests {
    use super::super::correction::{AnchorPoint, BlockOut, ChannelOut};
    use super::super::{
        ChannelMode, CorrectionMode, PredictorMode, QuantMode, ReceiverClass, CODE_LIMIT,
    };
    use super::{read_stream, write_stream, StreamHeader, FLAG_APPROXIMATE};

    fn header() -> StreamHeader {
        StreamHeader {
            predictor: PredictorMode::Stored,
            channel_mode: ChannelMode::Independent,
            quant_mode: QuantMode::Uniform,
            correction: CorrectionMode::Sample,
            receiver: ReceiverClass::R0,
            source_channels: 1,
            delivery_channels: 1,
            anchor_period: 64,
            packet_frames: 64,
            bandwidth_hz: 24_000,
            flags: FLAG_APPROXIMATE,
            source_rate: 48_000,
            delivery_rate: 48_000,
            source_frames: 64,
            quant_shift: 4,
            zone_bits: 0,
            group: 1,
            decimation: 1,
            packet_count: 1,
        }
    }

    fn block(codes: Vec<i64>) -> BlockOut {
        let frames = codes.len() + 1;
        BlockOut {
            anchors: vec![AnchorPoint {
                at: 0,
                state: vec![vec![0]],
            }],
            channels: vec![ChannelOut {
                samples: vec![0; frames],
                codes,
                saturations: 0,
                overflows: 0,
                synthesised: 0,
                recovered: 0,
            }],
            gain: Vec::new(),
            period: Vec::new(),
            shifts: vec![4],
            high_shifts: vec![4],
            lpc_shifts: vec![0],
            coefs: vec![vec![]],
            mode: CorrectionMode::Sample,
        }
    }

    #[test]
    fn saturated_codes_use_fixed_width_and_round_trip() {
        let codes = vec![CODE_LIMIT; 63];
        let encoded = write_stream(&header(), &[block(codes.clone())]).expect("encode");
        assert_eq!(encoded.raw_sections, 1);
        let (_header, packets) =
            read_stream(&encoded.bytes, encoded.bytes.len(), 8_192).expect("decode");
        assert_eq!(packets[0].codes[0], codes);
    }

    #[test]
    fn small_codes_stay_on_the_rice_path() {
        let codes = vec![0, 1, -2, 3, -4];
        let encoded = write_stream(&header(), &[block(codes.clone())]).expect("encode");
        assert_eq!(encoded.raw_sections, 0);
        let (_header, packets) =
            read_stream(&encoded.bytes, encoded.bytes.len(), 8_192).expect("decode");
        assert_eq!(packets[0].codes[0], codes);
    }
}
