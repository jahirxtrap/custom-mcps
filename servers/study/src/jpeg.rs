use mozjpeg_rs::bitstream::VecBitWriter;
use mozjpeg_rs::consts::JPEG_NATURAL_ORDER;
use mozjpeg_rs::entropy::{ProgressiveEncoder, ProgressiveSymbolCounter};
use mozjpeg_rs::huffman::{DerivedTable, FrequencyCounter, HuffTable};
use mozjpeg_rs::progressive::{generate_mozjpeg_max_compression_generic_scans, generate_mozjpeg_max_compression_scans};

const SOI: u8 = 0xD8;
const EOI: u8 = 0xD9;
const SOS: u8 = 0xDA;
const DQT: u8 = 0xDB;
const DHT: u8 = 0xC4;
const DRI: u8 = 0xDD;
const BASELINE: u8 = 0xC0;
const EXTENDED: u8 = 0xC1;
const PROGRESSIVE: u8 = 0xC2;
const RESTARTS: std::ops::RangeInclusive<u8> = 0xD0..=0xD7;
const FRAMES: std::ops::RangeInclusive<u8> = 0xC0..=0xCF;
const PEEK: u32 = 9;
const MAX_BLOCKS: usize = 1_200_000;
const MAX_SCANS: usize = 100;
const MAX_SHIFT: u8 = 13;
const MAX_DC_BITS: u32 = 11;
const COEFFICIENT: u16 = 2048;
const PADDING: u32 = 16;
const LAST: u8 = 63;

type Block = [i16; 64];

struct Component {
    id: u8,
    h: usize,
    v: usize,
    quant: u8,
    cols: usize,
    wide: usize,
    high: usize,
    blocks: Vec<Block>,
}

struct Frame {
    width: usize,
    height: usize,
    mcu_cols: usize,
    mcu_rows: usize,
    components: Vec<Component>,
}

struct Scan {
    parts: Vec<(usize, usize, usize)>,
    ss: u8,
    se: u8,
    ah: u8,
    al: u8,
}

struct Decoded {
    head: Vec<u8>,
    frame: Frame,
}

struct Lookup {
    peek: Vec<(u8, u8)>,
    max: [i32; 18],
    offset: [i32; 17],
    values: Vec<u8>,
}

impl Lookup {
    fn new(bits: &[u8], values: &[u8]) -> Self {
        let mut peek = vec![(0, 0); 1 << PEEK];
        let mut max = [-1; 18];
        let mut offset = [0; 17];
        let (mut code, mut index) = (0i32, 0usize);
        for length in 1..=16usize {
            offset[length] = index as i32 - code;
            for _ in 0..bits[length - 1] {
                if length as u32 <= PEEK {
                    let shift = PEEK - length as u32;
                    let first = (code as usize) << shift;
                    for slot in peek.iter_mut().skip(first).take(1 << shift) {
                        *slot = (length as u8, values[index]);
                    }
                }
                code += 1;
                index += 1;
            }
            max[length] = if bits[length - 1] > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        max[17] = i32::MAX;
        Self {
            peek,
            max,
            offset,
            values: values.to_vec(),
        }
    }
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
    padded: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], at: usize) -> Self {
        Self {
            data,
            at,
            held: 0,
            count: 0,
            padded: 0,
        }
    }

    fn exhausted(&self) -> bool {
        self.padded > PADDING
    }

    fn fill(&mut self) {
        while self.count <= 48 {
            let byte = match self.data.get(self.at) {
                Some(0xFF) if self.data.get(self.at + 1) == Some(&0) => {
                    self.at += 2;
                    0xFF
                }
                Some(0xFF) | None => {
                    self.padded = self.padded.saturating_add(1);
                    0
                }
                Some(byte) => {
                    self.at += 1;
                    *byte
                }
            };
            self.held = (self.held << 8) | u64::from(byte);
            self.count += 8;
        }
    }

    fn take(&mut self, size: u32) -> i32 {
        if size == 0 {
            return 0;
        }
        if self.count < size {
            self.fill();
        }
        self.count -= size;
        ((self.held >> self.count) & ((1 << size) - 1)) as i32
    }

    fn signed(&mut self, size: u32) -> i32 {
        let value = self.take(size);
        if size > 0 && value < 1 << (size - 1) {
            value - (1 << size) + 1
        } else {
            value
        }
    }

    fn symbol(&mut self, table: &Lookup) -> Option<u8> {
        if self.count < 16 {
            self.fill();
        }
        let ahead = ((self.held >> (self.count - PEEK)) & ((1 << PEEK) - 1)) as usize;
        let (length, value) = table.peek[ahead];
        if length > 0 {
            self.count -= u32::from(length);
            return Some(value);
        }
        let mut length = PEEK as usize + 1;
        while length <= 16 {
            let code = ((self.held >> (self.count - length as u32)) & ((1 << length) - 1)) as i32;
            if code <= table.max[length] {
                self.count -= length as u32;
                return table.values.get((code + table.offset[length]) as usize).copied();
            }
            length += 1;
        }
        None
    }

    fn restart(&mut self) -> Option<()> {
        self.held = 0;
        self.count = 0;
        self.padded = 0;
        while self.data.get(self.at) != Some(&0xFF) {
            self.at += 1;
            self.data.get(self.at)?;
        }
        while self.data.get(self.at) == Some(&0xFF) {
            self.at += 1;
        }
        let marker = self.data.get(self.at)?;
        self.at += 1;
        RESTARTS.contains(marker).then_some(())
    }
}

fn frame_of(payload: &[u8], size: usize) -> Option<Frame> {
    let (precision, count) = (*payload.first()?, usize::from(*payload.get(5)?));
    let word = |at: usize| Some(usize::from(*payload.get(at)?) << 8 | usize::from(*payload.get(at + 1)?));
    let (height, width) = (word(1)?, word(3)?);
    if precision != 8 || height == 0 || width == 0 || !matches!(count, 1 | 3) {
        return None;
    }
    let mut parts = Vec::new();
    for index in 0..count {
        let entry = payload.get(6 + index * 3..9 + index * 3)?;
        let (h, v) = (usize::from(entry[1] >> 4), usize::from(entry[1] & 15));
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
            return None;
        }
        parts.push((entry[0], h, v, entry[2]));
    }
    if count == 1 {
        parts[0].1 = 1;
        parts[0].2 = 1;
    }
    let h_max = parts.iter().map(|part| part.1).max()?;
    let v_max = parts.iter().map(|part| part.2).max()?;
    let (mcu_cols, mcu_rows) = (width.div_ceil(8 * h_max), height.div_ceil(8 * v_max));
    let total: usize = parts.iter().map(|part| mcu_cols * part.1 * mcu_rows * part.2).sum();
    let every_block_takes_a_bit = size.saturating_mul(8);
    if total > MAX_BLOCKS.min(every_block_takes_a_bit) {
        return None;
    }
    let components = parts
        .into_iter()
        .map(|(id, h, v, quant)| Component {
            id,
            h,
            v,
            quant,
            cols: mcu_cols * h,
            wide: (width * h).div_ceil(8 * h_max),
            high: (height * v).div_ceil(8 * v_max),
            blocks: vec![[0; 64]; mcu_cols * h * mcu_rows * v],
        })
        .collect();
    Some(Frame {
        width,
        height,
        mcu_cols,
        mcu_rows,
        components,
    })
}

fn scan_of(payload: &[u8], frame: &Frame, progressive: bool) -> Option<Scan> {
    let count = usize::from(*payload.first()?);
    if count == 0 || count > frame.components.len() {
        return None;
    }
    let mut parts = Vec::new();
    for index in 0..count {
        let entry = payload.get(1 + index * 2..3 + index * 2)?;
        let component = frame.components.iter().position(|part| part.id == entry[0])?;
        let (dc, ac) = (usize::from(entry[1] >> 4), usize::from(entry[1] & 15));
        if dc > 3 || ac > 3 {
            return None;
        }
        parts.push((component, dc, ac));
    }
    let tail = payload.get(1 + count * 2..4 + count * 2)?;
    let scan = Scan {
        parts,
        ss: tail[0],
        se: tail[1],
        ah: tail[2] >> 4,
        al: tail[2] & 15,
    };
    let band = if scan.ss == 0 {
        scan.se == 0
    } else {
        count == 1 && scan.ss <= scan.se && scan.se <= LAST
    };
    (!progressive || (band && scan.ah <= MAX_SHIFT && scan.al <= MAX_SHIFT)).then_some(scan)
}

fn sequential(bits: &mut Bits, block: &mut Block, last: &mut i32, dc: &Lookup, ac: &Lookup) -> Option<()> {
    let size = u32::from(bits.symbol(dc)?);
    if size > MAX_DC_BITS {
        return None;
    }
    *last += bits.signed(size);
    block[0] = i16::try_from(*last).ok()?;
    let mut k = 1usize;
    while k < 64 {
        let symbol = bits.symbol(ac)?;
        let (run, size) = (usize::from(symbol >> 4), u32::from(symbol & 15));
        if size == 0 {
            if run != 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += run;
        if k > 63 || size > 10 {
            return None;
        }
        block[JPEG_NATURAL_ORDER[k]] = bits.signed(size) as i16;
        k += 1;
    }
    Some(())
}

fn first_ac(bits: &mut Bits, block: &mut Block, scan: &Scan, run_left: &mut i32, table: &Lookup) -> Option<()> {
    if *run_left > 0 {
        *run_left -= 1;
        return Some(());
    }
    let mut k = usize::from(scan.ss);
    while k <= usize::from(scan.se) {
        let symbol = bits.symbol(table)?;
        let (run, size) = (u32::from(symbol >> 4), u32::from(symbol & 15));
        if size == 0 {
            if run < 15 {
                *run_left = (1 << run) - 1 + bits.take(run);
                break;
            }
            k += 16;
            continue;
        }
        k += run as usize;
        if k > 63 {
            return None;
        }
        block[JPEG_NATURAL_ORDER[k]] = (bits.signed(size) << scan.al) as i16;
        k += 1;
    }
    Some(())
}

fn correct(bits: &mut Bits, value: &mut i16, step: i16) {
    if bits.take(1) == 1 && *value & step == 0 {
        *value = value.saturating_add(if *value >= 0 { step } else { -step });
    }
}

fn refine_ac(bits: &mut Bits, block: &mut Block, scan: &Scan, run_left: &mut i32, table: &Lookup) -> Option<()> {
    let (step, end) = (1i16 << scan.al, usize::from(scan.se));
    let mut k = usize::from(scan.ss);
    if *run_left == 0 {
        while k <= end {
            let symbol = bits.symbol(table)?;
            let (mut run, size) = (i32::from(symbol >> 4), symbol & 15);
            let mut fresh = 0;
            if size == 0 {
                if run < 15 {
                    *run_left = (1 << run) + bits.take(run as u32);
                    break;
                }
            } else {
                fresh = if bits.take(1) == 1 { step } else { -step };
            }
            while k <= end {
                let value = &mut block[JPEG_NATURAL_ORDER[k]];
                if *value != 0 {
                    correct(bits, value, step);
                } else {
                    if run == 0 {
                        if fresh != 0 {
                            *value = fresh;
                        }
                        k += 1;
                        break;
                    }
                    run -= 1;
                }
                k += 1;
            }
        }
    }
    if *run_left > 0 {
        while k <= end {
            let value = &mut block[JPEG_NATURAL_ORDER[k]];
            if *value != 0 {
                correct(bits, value, step);
            }
            k += 1;
        }
        *run_left -= 1;
    }
    Some(())
}

struct Tables {
    dc: [Option<Lookup>; 4],
    ac: [Option<Lookup>; 4],
}

fn read_scan(
    data: &[u8],
    at: usize,
    frame: &mut Frame,
    scan: &Scan,
    tables: &Tables,
    interval: usize,
    progressive: bool,
) -> Option<usize> {
    let mut bits = Bits::new(data, at);
    let mut last = vec![0i32; frame.components.len()];
    let mut run_left = 0i32;
    let alone = scan.parts.len() == 1;
    let (units, across) = if alone {
        let part = &frame.components[scan.parts[0].0];
        (part.wide * part.high, part.wide)
    } else {
        (frame.mcu_cols * frame.mcu_rows, frame.mcu_cols)
    };
    for unit in 0..units {
        if interval > 0 && unit > 0 && unit % interval == 0 {
            bits.restart()?;
            last.fill(0);
            run_left = 0;
        }
        if bits.exhausted() {
            return None;
        }
        for (index, dc, ac) in &scan.parts {
            let part = &mut frame.components[*index];
            let (h, v) = if alone { (1, 1) } else { (part.h, part.v) };
            for inner in 0..h * v {
                let column = unit % across * h + inner % h;
                let row = unit / across * v + inner / h;
                let block = &mut part.blocks[row * part.cols + column];
                let (dc, ac) = (tables.dc[*dc].as_ref(), tables.ac[*ac].as_ref());
                if !progressive {
                    sequential(&mut bits, block, &mut last[*index], dc?, ac?)?;
                } else if scan.ss > 0 && scan.ah == 0 {
                    first_ac(&mut bits, block, scan, &mut run_left, ac?)?;
                } else if scan.ss > 0 {
                    refine_ac(&mut bits, block, scan, &mut run_left, ac?)?;
                } else if scan.ah == 0 {
                    let size = u32::from(bits.symbol(dc?)?);
                    if size > MAX_DC_BITS {
                        return None;
                    }
                    last[*index] += bits.signed(size);
                    block[0] = i16::try_from(last[*index] << scan.al).ok()?;
                } else if bits.take(1) == 1 {
                    block[0] |= 1 << scan.al;
                }
            }
        }
    }
    let mut next = bits.at.saturating_sub((bits.count / 8) as usize).max(at);
    while !(data.get(next) == Some(&0xFF)
        && data
            .get(next + 1)
            .is_some_and(|marker| !matches!(marker, 0 | 0xFF) && !RESTARTS.contains(marker)))
    {
        next += 1;
        data.get(next)?;
    }
    Some(next)
}

fn huffman(payload: &[u8], tables: &mut Tables) -> Option<()> {
    let mut at = 0;
    while at < payload.len() {
        let (class, slot) = (payload[at] >> 4, usize::from(payload[at] & 15));
        let bits = payload.get(at + 1..at + 17)?;
        let count: usize = bits.iter().map(|count| usize::from(*count)).sum();
        let values = payload.get(at + 17..at + 17 + count)?;
        let space: usize = bits
            .iter()
            .enumerate()
            .map(|(index, count)| usize::from(*count) << (15 - index))
            .sum();
        if slot > 3 || count > 256 || space > 1 << 16 {
            return None;
        }
        let target = if class == 0 { &mut tables.dc } else { &mut tables.ac };
        target[slot] = Some(Lookup::new(bits, values));
        at += 17 + count;
    }
    Some(())
}

fn decode(data: &[u8]) -> Option<Decoded> {
    if data.get(..2) != Some(&[0xFF, SOI]) {
        return None;
    }
    let mut head = vec![0xFF, SOI];
    let mut frame: Option<Frame> = None;
    let mut tables = Tables {
        dc: Default::default(),
        ac: Default::default(),
    };
    let (mut interval, mut progressive, mut scans, mut at) = (0, false, 0usize, 2);
    loop {
        while data.get(at) == Some(&0xFF) && data.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        if *data.get(at)? != 0xFF {
            return None;
        }
        let marker = *data.get(at + 1)?;
        if marker == EOI {
            break;
        }
        let length = usize::from(*data.get(at + 2)?) << 8 | usize::from(*data.get(at + 3)?);
        let payload = data.get(at + 4..at + 2 + length.max(2))?;
        let segment = &data[at..at + 2 + length.max(2)];
        at += 2 + length.max(2);
        match marker {
            DHT => huffman(payload, &mut tables)?,
            DRI => interval = usize::from(*payload.first()?) << 8 | usize::from(*payload.get(1)?),
            BASELINE | EXTENDED | PROGRESSIVE => {
                if frame.is_some() {
                    return None;
                }
                progressive = marker == PROGRESSIVE;
                frame = Some(frame_of(payload, data.len())?);
            }
            SOS => {
                let target = frame.as_mut()?;
                let scan = scan_of(payload, target, progressive)?;
                at = read_scan(data, at, target, &scan, &tables, interval, progressive)?;
                scans += 1;
                if scans > MAX_SCANS {
                    return None;
                }
            }
            DQT if scans > 0 => return None,
            marker if FRAMES.contains(&marker) => return None,
            _ => head.extend_from_slice(segment),
        }
    }
    let frame = frame?;
    let legal = frame
        .components
        .iter()
        .flat_map(|part| part.blocks.as_flattened())
        .all(|value| value.unsigned_abs() < COEFFICIENT);
    (scans > 0 && legal).then_some(Decoded { head, frame })
}

fn segment(out: &mut Vec<u8>, marker: u8, payload: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&(payload.len() as u16 + 2).to_be_bytes());
    out.extend_from_slice(payload);
}

fn table(counter: &mut FrequencyCounter, dc: bool) -> Option<(HuffTable, DerivedTable)> {
    if counter.counts.iter().all(|count| *count == 0) {
        counter.count(0);
    }
    let made = counter.generate_table().ok()?;
    let derived = DerivedTable::from_huff_table(&made, dc).ok()?;
    Some((made, derived))
}

fn define(out: &mut Vec<u8>, class_and_slot: u8, table: &HuffTable) {
    let count: usize = table.bits[1..].iter().map(|count| usize::from(*count)).sum();
    let mut payload = vec![class_and_slot];
    payload.extend_from_slice(&table.bits[1..]);
    payload.extend_from_slice(&table.huffval[..count]);
    segment(out, DHT, &payload);
}

fn dc_blocks(frame: &Frame) -> impl Iterator<Item = (usize, &Block)> {
    let units = (0..frame.mcu_rows).flat_map(|row| (0..frame.mcu_cols).map(move |column| (row, column)));
    units.flat_map(|(row, column)| {
        frame.components.iter().enumerate().flat_map(move |(index, part)| {
            (0..part.h * part.v).map(move |inner| {
                let at = (row * part.v + inner / part.h) * part.cols + column * part.h + inner % part.h;
                (index, &part.blocks[at])
            })
        })
    })
}

fn ac_blocks(part: &Component) -> impl Iterator<Item = &Block> {
    (0..part.high).flat_map(|row| part.blocks[row * part.cols..row * part.cols + part.wide].iter())
}

fn encode(decoded: &Decoded) -> Option<Vec<u8>> {
    let frame = &decoded.frame;
    let count = frame.components.len() as u8;
    let mut out = decoded.head.clone();
    let mut header = vec![8];
    header.extend_from_slice(&(frame.height as u16).to_be_bytes());
    header.extend_from_slice(&(frame.width as u16).to_be_bytes());
    header.push(count);
    for part in &frame.components {
        header.extend_from_slice(&[part.id, (part.h << 4 | part.v) as u8, part.quant]);
    }
    segment(&mut out, PROGRESSIVE, &header);
    let script = if count == 3 {
        generate_mozjpeg_max_compression_scans(count)
    } else {
        generate_mozjpeg_max_compression_generic_scans(count)
    };
    for scan in script {
        let used = &scan.component_index[..usize::from(scan.comps_in_scan)];
        let mut writer = VecBitWriter::new_vec();
        let mut counter = ProgressiveSymbolCounter::new();
        let mut selectors = Vec::new();
        if scan.ss == 0 {
            let mut counts = [FrequencyCounter::new(), FrequencyCounter::new()];
            for (index, block) in dc_blocks(frame) {
                counter.count_dc_first(block, index, scan.al, &mut counts[index.min(1)]);
            }
            let tables: Vec<(HuffTable, DerivedTable)> = counts
                .iter_mut()
                .take(usize::from(count.min(2)))
                .map(|counts| table(counts, true))
                .collect::<Option<_>>()?;
            for (slot, (made, _)) in tables.iter().enumerate() {
                define(&mut out, slot as u8, made);
            }
            let mut encoder = ProgressiveEncoder::new(&mut writer);
            for (index, block) in dc_blocks(frame) {
                encoder
                    .encode_dc_first(block, index, &tables[index.min(1)].1, scan.al)
                    .ok()?;
            }
            encoder.finish_scan(None).ok()?;
            selectors.extend(used.iter().map(|index| (*index, index.min(&1) << 4)));
        } else {
            let part = &frame.components[usize::from(used[0])];
            let mut counts = FrequencyCounter::new();
            for block in ac_blocks(part) {
                if scan.ah == 0 {
                    counter.count_ac_first(block, scan.ss, scan.se, scan.al, &mut counts);
                } else {
                    counter.count_ac_refine(block, scan.ss, scan.se, scan.ah, scan.al, &mut counts);
                }
            }
            counter.finish_scan(Some(&mut counts));
            let (made, derived) = table(&mut counts, false)?;
            define(&mut out, 0x10, &made);
            let mut encoder = ProgressiveEncoder::new(&mut writer);
            for block in ac_blocks(part) {
                let written = if scan.ah == 0 {
                    encoder.encode_ac_first(block, scan.ss, scan.se, scan.al, &derived)
                } else {
                    encoder.encode_ac_refine(block, scan.ss, scan.se, scan.ah, scan.al, &derived)
                };
                written.ok()?;
            }
            encoder.finish_scan(Some(&derived)).ok()?;
            selectors.push((used[0], 0));
        }
        let mut payload = vec![selectors.len() as u8];
        for (index, tables) in selectors {
            payload.extend_from_slice(&[frame.components[usize::from(index)].id, tables]);
        }
        payload.extend_from_slice(&[scan.ss, scan.se.min(LAST), scan.ah << 4 | scan.al]);
        segment(&mut out, SOS, &payload);
        out.extend_from_slice(&writer.into_bytes());
    }
    out.extend_from_slice(&[0xFF, EOI]);
    Some(out)
}

fn same_picture(one: &Frame, other: &Frame) -> bool {
    one.components.len() == other.components.len()
        && dc_blocks(one)
            .zip(dc_blocks(other))
            .all(|((_, a), (_, b))| a[0] == b[0])
        && one
            .components
            .iter()
            .zip(&other.components)
            .all(|(a, b)| ac_blocks(a).eq(ac_blocks(b)))
}

pub fn repack(data: &[u8]) -> Option<Vec<u8>> {
    let decoded = decode(data)?;
    let packed = encode(&decoded)?;
    let smaller = packed.len() < data.len();
    (smaller && same_picture(&decoded.frame, &decode(&packed)?.frame)).then_some(packed)
}

pub fn channels(data: &[u8]) -> Option<u8> {
    let mut at = 2;
    while *data.get(at)? == 0xFF {
        let marker = *data.get(at + 1)?;
        if marker == 0xFF {
            at += 1;
            continue;
        }
        let length = usize::from(*data.get(at + 2)?) << 8 | usize::from(*data.get(at + 3)?);
        if FRAMES.contains(&marker) && marker != DHT && marker != 0xC8 && marker != 0xCC {
            return data.get(at + 9).copied();
        }
        at += 2 + length.max(2);
    }
    None
}

#[cfg(test)]
mod tests {
    use mozjpeg_rs::{Encoder, Preset, Subsampling};

    use super::*;

    fn picture(width: usize, height: usize) -> Vec<u8> {
        (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    let wave = ((x * 7 + y * 3) % 97) as u8;
                    [(x * 255 / width) as u8, wave.wrapping_mul(2), (y * 255 / height) as u8]
                })
            })
            .collect()
    }

    fn pixels(data: &[u8]) -> Vec<u8> {
        image::load_from_memory(data).expect("decodes").into_rgb8().into_raw()
    }

    #[test]
    fn repacked_photos_decode_to_the_same_pixels() {
        for (width, height) in [(200usize, 120usize), (173, 91), (17, 33)] {
            for sampling in [Subsampling::S444, Subsampling::S420] {
                let plain = Encoder::new(Preset::BaselineFastest)
                    .quality(88)
                    .subsampling(sampling)
                    .encode_rgb(&picture(width, height), width as u32, height as u32)
                    .expect("encodes");
                let decoded = decode(&plain).expect("reads");
                let packed = encode(&decoded).expect("writes");
                assert!(same_picture(
                    &decoded.frame,
                    &decode(&packed).expect("reads its own").frame
                ));
                assert_eq!(pixels(&plain), pixels(&packed), "{width}x{height}");
            }
        }
    }

    #[test]
    fn a_progressive_photo_is_read_back_and_a_broken_one_is_left_alone() {
        let source = picture(160, 96);
        let progressive = Encoder::new(Preset::ProgressiveBalanced)
            .quality(80)
            .encode_rgb(&source, 160, 96)
            .expect("encodes");
        let packed = encode(&decode(&progressive).expect("reads")).expect("writes");
        assert_eq!(pixels(&progressive), pixels(&packed));
        assert!(repack(&progressive[..progressive.len() / 2]).is_none());
        assert!(repack(b"not a photo").is_none());
        assert_eq!(channels(&progressive), Some(3));
    }

    #[test]
    fn a_damaged_photo_never_breaks_the_reader() {
        let source = picture(64, 48);
        let baseline = Encoder::new(Preset::BaselineFastest).quality(85);
        let progressive = Encoder::new(Preset::ProgressiveBalanced).quality(85);
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        for whole in [baseline, progressive].map(|encoder| encoder.encode_rgb(&source, 64, 48).expect("encodes")) {
            for _ in 0..6000 {
                let mut broken = whole.clone();
                for _ in 0..=random(4) {
                    let at = random(broken.len());
                    broken[at] = random(256) as u8;
                }
                if let Some(decoded) = decode(&broken) {
                    let _ = encode(&decoded);
                }
            }
        }
    }

    #[test]
    fn a_scan_that_points_outside_the_block_is_refused() {
        let mut data = Encoder::new(Preset::ProgressiveBalanced)
            .quality(80)
            .encode_rgb(&picture(64, 48), 64, 48)
            .expect("encodes");
        let scans: Vec<usize> = (0..data.len() - 1)
            .filter(|at| data[*at..at + 2] == [0xFF, SOS])
            .collect();
        for start in scans {
            let end_of_band = start + 6 + usize::from(data[start + 4]) * 2;
            let kept = std::mem::replace(&mut data[end_of_band], 200);
            assert!(decode(&data).is_none());
            data[end_of_band] = kept;
        }
        assert!(decode(&data).is_some());
    }
}
