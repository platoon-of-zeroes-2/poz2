//! A small JPEG decoder for the menu's own wallpapers: baseline and progressive Huffman
//! files of 8 bits with one or three components.
//!
//! The client is built without a JPEG crate, and these pictures and the paper of
//! [`crate::ui_theme`] are the only JPEGs it reads. They ship inside the program, so a broken file is a build mistake: [`decode`] answers
//! `None` to it and nothing is recovered.

/// `(width, height, RGBA pixels)`.
pub(crate) type Picture = (u32, u32, Vec<u8>);

const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];

/// Canonical Huffman codes: for each length the first code, how many there are, and where
/// their symbols begin.
#[derive(Clone, Default)]
struct Huffman {
    first: [i32; 17],
    count: [i32; 17],
    start: [usize; 17],
    symbols: Vec<u8>,
}

impl Huffman {
    fn new(counts: &[u8], symbols: &[u8]) -> Self {
        let mut table = Self { symbols: symbols.to_vec(), ..Self::default() };
        let (mut code, mut at) = (0i32, 0usize);
        for len in 1..=16 {
            let n = i32::from(counts[len - 1]);
            (table.first[len], table.count[len], table.start[len]) = (code, n, at);
            code = (code + n) << 1;
            at += n as usize;
        }
        table
    }
}

struct Component {
    id: u8,
    h: usize,
    v: usize,
    quant: usize,
    /// Blocks a row, whole MCUs.
    stride: usize,
    /// Blocks that hold picture, across and down: what a scan of this component alone codes.
    own: (usize, usize),
    coefs: Vec<[i16; 64]>,
    dc: usize,
    ac: usize,
    pred: i32,
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    hold: u32,
    left: u32,
}

impl Bits<'_> {
    fn bit(&mut self) -> i32 {
        if self.left == 0 {
            let byte = self.data.get(self.at).copied().unwrap_or(0);
            let marker = byte == 0xFF && self.data.get(self.at + 1).is_none_or(|next| *next != 0);
            // The entropy data ends at a marker; what is read past it is zero.
            self.hold = if marker { 0 } else { u32::from(byte) };
            if !marker {
                self.at += if byte == 0xFF { 2 } else { 1 };
            }
            self.left = 8;
        }
        self.left -= 1;
        ((self.hold >> self.left) & 1) as i32
    }

    fn bits(&mut self, n: u32) -> i32 {
        (0..n).fold(0, |v, _| (v << 1) | self.bit())
    }

    /// `n` bits as the signed number they stand for.
    fn signed(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        let v = self.bits(n);
        if v < 1 << (n - 1) { v - (1 << n) + 1 } else { v }
    }

    fn symbol(&mut self, table: &Huffman) -> Option<u8> {
        let mut code = 0;
        for len in 1..=16 {
            code = (code << 1) | self.bit();
            let nth = code - table.first[len];
            if nth < table.count[len] {
                return table.symbols.get(table.start[len] + usize::try_from(nth).ok()?).copied();
            }
        }
        None
    }

    /// Step over a restart marker.
    fn restart(&mut self) {
        self.left = 0;
        while self.at + 1 < self.data.len() {
            if self.data[self.at] == 0xFF && (0xD0..=0xD7).contains(&self.data[self.at + 1]) {
                self.at += 2;
                return;
            }
            self.at += 1;
        }
    }
}

/// One scan's part of the spectrum and of the precision.
#[derive(Clone, Copy)]
struct Scan {
    progressive: bool,
    from: usize,
    to: usize,
    high: u32,
    low: u32,
}

impl Scan {
    fn block(
        self,
        bits: &mut Bits<'_>,
        coefs: &mut [i16; 64],
        pred: &mut i32,
        run: &mut u32,
        dc: &Huffman,
        ac: &Huffman,
    ) -> Option<()> {
        let mut k = self.from;
        if k == 0 {
            if self.high == 0 {
                let size = u32::from(bits.symbol(dc)?);
                *pred += bits.signed(size.min(16));
                coefs[0] = (*pred << self.low) as i16;
            } else if bits.bit() == 1 {
                coefs[0] |= 1 << self.low;
            }
            k = 1;
        }
        if self.to == 0 {
            return Some(());
        }
        if self.high != 0 {
            return self.refine(bits, coefs, run, ac, k);
        }
        if *run > 0 {
            *run -= 1;
            return Some(());
        }
        while k <= self.to {
            let symbol = bits.symbol(ac)?;
            let (zeros, size) = (usize::from(symbol >> 4), u32::from(symbol & 15));
            if size == 0 {
                if zeros == 15 {
                    k += 16;
                    continue;
                }
                if self.progressive {
                    *run = (1 << zeros) - 1 + bits.bits(zeros as u32) as u32;
                }
                break;
            }
            k += zeros;
            let place = usize::from(*ZIGZAG.get(k)?);
            coefs[place] = (bits.signed(size) << self.low) as i16;
            k += 1;
        }
        Some(())
    }

    /// One more bit of precision for coefficients an earlier scan began.
    fn refine(self, bits: &mut Bits<'_>, coefs: &mut [i16; 64], run: &mut u32, ac: &Huffman, mut k: usize) -> Option<()> {
        let one = 1i16 << self.low;
        let correct = |bits: &mut Bits<'_>, c: &mut i16| {
            if bits.bit() == 1 && *c & one == 0 {
                *c += if *c > 0 { one } else { -one };
            }
        };
        if *run == 0 {
            while k <= self.to {
                let symbol = bits.symbol(ac)?;
                let (mut zeros, size) = (i32::from(symbol >> 4), symbol & 15);
                let mut fresh = 0;
                if size != 0 {
                    fresh = if bits.bit() == 1 { one } else { -one };
                } else if zeros < 15 {
                    *run = (1 << zeros) + bits.bits(zeros as u32) as u32;
                    break;
                }
                while k <= self.to {
                    let c = &mut coefs[usize::from(ZIGZAG[k])];
                    k += 1;
                    if *c != 0 {
                        correct(bits, c);
                    } else if zeros == 0 {
                        *c = fresh;
                        break;
                    } else {
                        zeros -= 1;
                    }
                }
            }
        }
        if *run > 0 {
            while k <= self.to {
                let c = &mut coefs[usize::from(ZIGZAG[k])];
                k += 1;
                if *c != 0 {
                    correct(bits, c);
                }
            }
            *run -= 1;
        }
        Some(())
    }
}

/// The 8x8 samples of a block, by the plain separable transform.
fn inverse_dct(coefs: &[i16; 64], quant: &[u16; 64], waves: &[[f32; 8]; 8]) -> [u8; 64] {
    let mut rows = [0f32; 64];
    for v in 0..8 {
        for u in 0..8 {
            let c = f32::from(coefs[v * 8 + u]) * f32::from(quant[v * 8 + u]);
            if c != 0.0 {
                for x in 0..8 {
                    rows[v * 8 + x] += c * waves[u][x];
                }
            }
        }
    }
    let mut out = [0u8; 64];
    for x in 0..8 {
        let mut column = [0f32; 8];
        for v in 0..8 {
            let c = rows[v * 8 + x];
            if c != 0.0 {
                for (y, sum) in column.iter_mut().enumerate() {
                    *sum += c * waves[v][y];
                }
            }
        }
        for (y, sum) in column.iter().enumerate() {
            out[y * 8 + x] = (sum + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// A component's samples, a byte each.
struct Plane {
    width: usize,
    /// The part that holds picture.
    own: (usize, usize),
    samples: Vec<u8>,
}

impl Plane {
    fn of(c: &Component, quant: &[u16; 64], own: (usize, usize)) -> Self {
        let mut waves = [[0f32; 8]; 8];
        for (u, wave) in waves.iter_mut().enumerate() {
            let scale = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 / 2.0 } else { 0.5 };
            for (x, w) in wave.iter_mut().enumerate() {
                *w = scale * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos();
            }
        }
        let width = c.stride * 8;
        let mut samples = vec![0u8; c.coefs.len() * 64];
        for (i, coefs) in c.coefs.iter().enumerate() {
            let (left, top) = (i % c.stride * 8, i / c.stride * 8);
            for (y, line) in inverse_dct(coefs, quant, &waves).as_chunks::<8>().0.iter().enumerate() {
                let at = (top + y) * width + left;
                samples[at..at + 8].copy_from_slice(line);
            }
        }
        Self { width, own, samples }
    }

    /// The sample at `x`, `y` in the plane's own pixels, blended from the four round it.
    fn blend(&self, x: f32, y: f32) -> f32 {
        let (x, y) = (x.clamp(0.0, (self.own.0 - 1) as f32), y.clamp(0.0, (self.own.1 - 1) as f32));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.own.0 - 1), (y0 + 1).min(self.own.1 - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: usize, y: usize| f32::from(self.samples[y * self.width + x]);
        let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
        let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
        top * (1.0 - fy) + bottom * fy
    }
}

pub(crate) fn decode(data: &[u8]) -> Option<Picture> {
    let mut quants = [[1u16; 64]; 4];
    let mut tables: [[Huffman; 4]; 2] = Default::default();
    let (mut width, mut height, mut progressive) = (0usize, 0usize, false);
    let mut parts: Vec<Component> = Vec::new();
    let mut restart_every = 0usize;
    let word = |at: usize| Some(usize::from(*data.get(at)?) << 8 | usize::from(*data.get(at + 1)?));
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    while at + 4 <= data.len() {
        if data[at] != 0xFF || matches!(data[at + 1], 0x00 | 0xD0..=0xD7 | 0xFF) {
            at += 1;
            continue;
        }
        let marker = data[at + 1];
        if marker == 0xD9 {
            break;
        }
        let end = at + 2 + word(at + 2)?;
        let body = data.get(at + 4..end)?;
        at = end;
        match marker {
            0xDB => {
                let mut body = body;
                while let Some((head, rest)) = body.split_first() {
                    let wide = head >> 4 != 0;
                    let size = if wide { 128 } else { 64 };
                    let values = rest.get(..size)?;
                    let table = quants.get_mut(usize::from(head & 15))?;
                    for (i, place) in ZIGZAG.iter().enumerate() {
                        table[usize::from(*place)] = match wide {
                            true => u16::from_be_bytes([values[i * 2], values[i * 2 + 1]]),
                            false => u16::from(values[i]),
                        };
                    }
                    body = &rest[size..];
                }
            }
            0xC4 => {
                let mut body = body;
                while let Some((head, rest)) = body.split_first() {
                    let counts = rest.get(..16)?;
                    let n: usize = counts.iter().map(|c| usize::from(*c)).sum();
                    let class = tables.get_mut(usize::from(head >> 4))?;
                    *class.get_mut(usize::from(head & 15))? = Huffman::new(counts, rest.get(16..16 + n)?);
                    body = &rest[16 + n..];
                }
            }
            0xC0..=0xC2 => {
                progressive = marker == 0xC2;
                let n = usize::from(*body.get(5)?);
                if body[0] != 8 || !matches!(n, 1 | 3) {
                    return None;
                }
                height = usize::from(u16::from_be_bytes([body[1], body[2]]));
                width = usize::from(u16::from_be_bytes([body[3], body[4]]));
                let specs = body.get(6..6 + 3 * n)?.as_chunks::<3>().0;
                let most = |shift: u8| specs.iter().map(|s| usize::from(s[1] >> shift & 15)).max();
                let (hmax, vmax) = (most(4)?, most(0)?);
                if width == 0 || height == 0 || specs.iter().any(|s| s[1] >> 4 == 0 || s[1] & 15 == 0 || s[2] > 3) {
                    return None;
                }
                let (across, down) = (width.div_ceil(8 * hmax), height.div_ceil(8 * vmax));
                parts = specs
                    .iter()
                    .map(|&[id, hv, quant]| {
                        let (h, v) = (usize::from(hv >> 4), usize::from(hv & 15));
                        Component {
                            id,
                            h,
                            v,
                            quant: usize::from(quant),
                            stride: across * h,
                            own: ((width * h).div_ceil(8 * hmax), (height * v).div_ceil(8 * vmax)),
                            coefs: vec![[0; 64]; across * h * down * v],
                            dc: 0,
                            ac: 0,
                            pred: 0,
                        }
                    })
                    .collect();
            }
            0xDD => restart_every = usize::from(u16::from_be_bytes([*body.first()?, *body.get(1)?])),
            0xDA => {
                let n = usize::from(*body.first()?);
                let mut chosen = Vec::new();
                for spec in body.get(1..1 + 2 * n)?.as_chunks::<2>().0 {
                    let i = parts.iter().position(|c| c.id == spec[0])?;
                    (parts[i].dc, parts[i].ac) = (usize::from(spec[1] >> 4 & 3), usize::from(spec[1] & 3));
                    chosen.push(i);
                }
                let last = body.get(1 + 2 * n..4 + 2 * n)?;
                let scan = Scan {
                    progressive,
                    from: usize::from(last[0]),
                    to: usize::from(last[1]).min(63),
                    high: u32::from(last[2] >> 4),
                    low: u32::from(last[2] & 15),
                };
                at = read_scan(data, at, scan, &chosen, &mut parts, &tables, restart_every)?;
            }
            // Every other way to code a frame.
            0xC3 | 0xC5..=0xCF => return None,
            _ => {}
        }
    }
    let (hmax, vmax) = (parts.iter().map(|c| c.h).max()?, parts.iter().map(|c| c.v).max()?);
    let planes: Vec<(Plane, f32, f32)> = parts
        .iter()
        .map(|c| {
            let own = ((width * c.h).div_ceil(hmax), (height * c.v).div_ceil(vmax));
            (Plane::of(c, &quants[c.quant], own), c.h as f32 / hmax as f32, c.v as f32 / vmax as f32)
        })
        .collect();
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let sample = |(plane, sx, sy): &(Plane, f32, f32)| {
                if *sx == 1.0 && *sy == 1.0 {
                    return f32::from(plane.samples[y * plane.width + x]);
                }
                plane.blend((x as f32 + 0.5) * sx - 0.5, (y as f32 + 0.5) * sy - 0.5)
            };
            let luma = sample(&planes[0]);
            let (cb, cr) = match &planes[..] {
                [_, cb, cr] => (sample(cb) - 128.0, sample(cr) - 128.0),
                _ => (0.0, 0.0),
            };
            let rgb = [luma + 1.402 * cr, luma - 0.344_136 * cb - 0.714_136 * cr, luma + 1.772 * cb];
            rgba.extend(rgb.map(|c| c.round().clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    Some((width as u32, height as u32, rgba))
}

/// Read one scan from `at` on; where the next marker is looked for.
fn read_scan(
    data: &[u8],
    at: usize,
    scan: Scan,
    chosen: &[usize],
    parts: &mut [Component],
    tables: &[[Huffman; 4]; 2],
    restart_every: usize,
) -> Option<usize> {
    let mut bits = Bits { data, at, hold: 0, left: 0 };
    let mut run = 0u32;
    chosen.iter().for_each(|&i| parts[i].pred = 0);
    let alone = chosen.len() == 1;
    let lead = &parts[*chosen.first()?];
    // One component alone comes block by block, several come MCU by MCU.
    let (across, down) = match alone {
        true => lead.own,
        false => (lead.stride / lead.h, lead.coefs.len() / lead.stride / lead.v),
    };
    for unit in 0..across * down {
        if restart_every > 0 && unit > 0 && unit % restart_every == 0 {
            bits.restart();
            run = 0;
            chosen.iter().for_each(|&i| parts[i].pred = 0);
        }
        let (ux, uy) = (unit % across, unit / across);
        for &i in chosen {
            let c = &mut parts[i];
            let (h, v) = if alone { (1, 1) } else { (c.h, c.v) };
            for by in 0..v {
                for bx in 0..h {
                    let block = (uy * v + by) * c.stride + ux * h + bx;
                    let (dc, ac) = (&tables[0][c.dc], &tables[1][c.ac]);
                    scan.block(&mut bits, c.coefs.get_mut(block)?, &mut c.pred, &mut run, dc, ac)?;
                }
            }
        }
    }
    Some(bits.at)
}
