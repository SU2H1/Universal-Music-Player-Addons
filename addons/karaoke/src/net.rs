//! The separation network: Spleeter's 2-stem U-Net (Deezer, MIT licence), run on the processor.
//!
//! It looks at a piece of the song's spectrum, 512 frames of 1,024 bins, and says how much of
//! each bin is the voice.  Six convolutions (5 × 5, every second place) make the picture
//! smaller and deeper, six transposed ones bring it back, each joined with the picture of the
//! same size on the way down.  Every step is one matrix product (`matrixmultiply`).

pub const FRAMES: usize = 512;
pub const BINS: usize = 1024;
const CH: [usize; 7] = [2, 16, 32, 64, 128, 256, 512];
const UP_IN: [usize; 6] = [512, 512, 256, 128, 64, 32];
const UP_OUT: [usize; 6] = [256, 128, 64, 32, 16, 1];
const EPS: f32 = 1e-3;

/// A batch normalisation as `x * scale + shift`.
struct Norm {
    scale: Vec<f32>,
    shift: Vec<f32>,
}

struct Layer {
    weight: Vec<f32>,
    bias: Vec<f32>,
}

/// One of the two networks (the voice, the rest).
struct Unet {
    down: Vec<Layer>,
    down_norm: Vec<Norm>,
    up: Vec<Layer>,
    up_norm: Vec<Norm>,
    last: Layer,
}

pub struct Net {
    voice: Unet,
    rest: Unet,
}

/// A 16-bit float as an `f32`.
fn half(b: u16) -> f32 {
    let sign = ((b >> 15) as u32) << 31;
    let exp = (b >> 10 & 31) as u32;
    let frac = (b & 1023) as u32;
    match exp {
        0 => {
            let v = frac as f32 * 2.0f32.powi(-24);
            if sign != 0 {
                -v
            } else {
                v
            }
        }
        31 => f32::from_bits(sign | 0x7f80_0000 | frac << 13),
        _ => f32::from_bits(sign | (exp + 112) << 23 | frac << 13),
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<Vec<f32>> {
        if self.0.len() < n * 2 {
            return None;
        }
        let (a, b) = self.0.split_at(n * 2);
        self.0 = b;
        Some(a.chunks_exact(2).map(|c| half(u16::from_le_bytes([c[0], c[1]]))).collect())
    }

    fn norm(&mut self, n: usize) -> Option<Norm> {
        let (gamma, beta, mean, var) = (self.take(n)?, self.take(n)?, self.take(n)?, self.take(n)?);
        let scale: Vec<f32> = gamma.iter().zip(&var).map(|(g, v)| g / (v + EPS).sqrt()).collect();
        let shift = beta.iter().zip(&mean).zip(&scale).map(|((b, m), s)| b - m * s).collect();
        Some(Norm { scale, shift })
    }

    fn unet(&mut self) -> Option<Unet> {
        let (mut down, mut down_norm, mut up, mut up_norm) = (vec![], vec![], vec![], vec![]);
        for i in 0..6 {
            down.push(Layer { weight: self.take(CH[i] * CH[i + 1] * 25)?, bias: self.take(CH[i + 1])? });
            if i < 5 {
                down_norm.push(self.norm(CH[i + 1])?);
            }
        }
        for i in 0..6 {
            up.push(Layer { weight: self.take(UP_IN[i] * UP_OUT[i] * 25)?, bias: self.take(UP_OUT[i])? });
            up_norm.push(self.norm(UP_OUT[i])?);
        }
        let last = Layer { weight: self.take(32)?, bias: self.take(2)? };
        Some(Unet { down, down_norm, up, up_norm, last })
    }
}

/// channels × height × width numbers
struct Picture {
    c: usize,
    h: usize,
    w: usize,
    v: Vec<f32>,
}

/// `c = a × b` for matrices stored by rows (`m` × `k` and `k` × `n`).
fn product(m: usize, k: usize, n: usize, a: &[f32], a_by_columns: bool, b: &[f32], c: &mut [f32]) {
    assert!(a.len() >= m * k && b.len() >= k * n && c.len() >= m * n);
    let (rsa, csa) = if a_by_columns { (1, m as isize) } else { (k as isize, 1) };
    // (the sizes were checked above)
    unsafe { matrixmultiply::sgemm(m, k, n, 1.0, a.as_ptr(), rsa, csa, b.as_ptr(), n as isize, 1, 0.0, c.as_mut_ptr(), n as isize, 1) };
}

/// A 5 × 5 convolution at every second place, the edges filled as TensorFlow's "same" does
/// (one row before, two after).
fn conv(x: &Picture, l: &Layer, out: usize) -> Picture {
    let (h, w) = (x.h / 2, x.w / 2);
    let k = x.c * 25;
    let mut cols = vec![0.0f32; k * h * w];
    for c in 0..x.c {
        for i in 0..5 {
            for j in 0..5 {
                let row = &mut cols[(c * 25 + i * 5 + j) * h * w..][..h * w];
                for y in 0..h {
                    let sy = (y * 2 + i) as isize - 1;
                    if sy < 0 || sy >= x.h as isize {
                        continue;
                    }
                    let line = &x.v[(c * x.h + sy as usize) * x.w..][..x.w];
                    let to = &mut row[y * w..][..w];
                    for (px, t) in to.iter_mut().enumerate() {
                        let sx = (px * 2 + j) as isize - 1;
                        if sx >= 0 && sx < x.w as isize {
                            *t = line[sx as usize];
                        }
                    }
                }
            }
        }
    }
    let mut v = vec![0.0f32; out * h * w];
    product(out, k, h * w, &l.weight, false, &cols, &mut v);
    for (plane, b) in v.chunks_exact_mut(h * w).zip(&l.bias) {
        plane.iter_mut().for_each(|x| *x += b);
    }
    Picture { c: out, h, w, v }
}

/// The transposed convolution, twice the size, cut as TensorFlow's "same" does.
fn unconv(x: &Picture, l: &Layer, out: usize) -> Picture {
    let (n, h, w) = (x.h * x.w, x.h * 2, x.w * 2);
    let k = out * 25;
    // weight: inputs × (outputs × 25); its transpose × the picture
    let mut cols = vec![0.0f32; k * n];
    product(k, x.c, n, &l.weight, true, &x.v, &mut cols);
    let mut v = vec![0.0f32; out * h * w];
    for c in 0..out {
        let plane = &mut v[c * h * w..][..h * w];
        plane.fill(l.bias[c]);
        for i in 0..5 {
            for j in 0..5 {
                let row = &cols[(c * 25 + i * 5 + j) * n..][..n];
                for y in 0..x.h {
                    let ty = (y * 2 + i) as isize - 1;
                    if ty < 0 || ty >= h as isize {
                        continue;
                    }
                    let to = &mut plane[ty as usize * w..][..w];
                    for (px, s) in row[y * x.w..][..x.w].iter().enumerate() {
                        let tx = (px * 2 + j) as isize - 1;
                        if tx >= 0 && tx < w as isize {
                            to[tx as usize] += s;
                        }
                    }
                }
            }
        }
    }
    Picture { c: out, h, w, v }
}

fn normed(x: &Picture, n: &Norm, leak: Option<f32>) -> Picture {
    let mut v = x.v.clone();
    for (c, plane) in v.chunks_exact_mut(x.h * x.w).enumerate() {
        let (a, b) = (n.scale[c], n.shift[c]);
        for p in plane {
            *p = *p * a + b;
            if let Some(leak) = leak {
                if *p < 0.0 {
                    *p *= leak;
                }
            }
        }
    }
    Picture { v, ..*x }
}

fn joined(a: Picture, b: Picture) -> Picture {
    let mut v = a.v;
    v.extend_from_slice(&b.v);
    Picture { c: a.c + b.c, h: a.h, w: a.w, v }
}

impl Unet {
    /// The part of the picture (two channels of `FRAMES` × `BINS`) that is this network's.
    fn run(&self, x: &Picture) -> Vec<f32> {
        let mut kept: Vec<Picture> = vec![];
        let mut now = conv(x, &self.down[0], CH[1]);
        for i in 1..6 {
            let next = conv(&normed(&now, &self.down_norm[i - 1], Some(0.2)), &self.down[i], CH[i + 1]);
            kept.push(now);
            now = next;
        }
        for i in 0..6 {
            let mut up = unconv(&now, &self.up[i], UP_OUT[i]);
            up.v.iter_mut().for_each(|v| *v = v.max(0.0));
            let up = normed(&up, &self.up_norm[i], None);
            now = match kept.pop() {
                Some(k) => joined(k, up),
                None => up,
            };
        }
        // the last one: 4 × 4, its points two apart, for the two channels
        let (h, w) = (now.h, now.w);
        let mut out = vec![0.0f32; 2 * h * w];
        for c in 0..2 {
            let plane = &mut out[c * h * w..][..h * w];
            plane.fill(self.last.bias[c]);
            for i in 0..4 {
                for j in 0..4 {
                    let k = self.last.weight[c * 16 + i * 4 + j];
                    for y in 0..h {
                        let sy = (y + i * 2) as isize - 3;
                        if sy < 0 || sy >= h as isize {
                            continue;
                        }
                        let line = &now.v[sy as usize * w..][..w];
                        // px + 2j − 3 inside the line
                        let shift = j as isize * 2 - 3;
                        let from = (-shift).max(0) as usize;
                        let to = (w as isize - shift).min(w as isize) as usize;
                        let row = &mut plane[y * w..][..w];
                        for px in from..to {
                            row[px] += k * line[(px as isize + shift) as usize];
                        }
                    }
                }
            }
        }
        for (o, m) in out.iter_mut().zip(&x.v) {
            *o = m / (1.0 + (-*o).exp());
        }
        out
    }
}

impl Net {
    /// The weights as `prepare.py` packs them.
    pub fn read(data: &[u8]) -> Option<Net> {
        let mut r = Reader(data.strip_prefix(b"UMPKNET1")?);
        let net = Net { voice: r.unet()?, rest: r.unet()? };
        r.0.is_empty().then_some(net)
    }

    /// How much of each bin is the voice, 0 to 1: two channels of `FRAMES` × `BINS` magnitudes.
    pub fn voice(&self, magnitudes: Vec<f32>) -> Vec<f32> {
        assert_eq!(magnitudes.len(), 2 * FRAMES * BINS);
        let x = Picture { c: 2, h: FRAMES, w: BINS, v: magnitudes };
        let (a, b) = (self.voice.run(&x), self.rest.run(&x));
        a.iter().zip(&b).map(|(a, b)| (a * a + 5e-11) / (a * a + b * b + 1e-10)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_are_read() {
        for (b, v) in [(0x0000u16, 0.0f32), (0x3c00, 1.0), (0xc000, -2.0), (0x3555, 0.333_251_95), (0x0001, 5.960_464_5e-8), (0x7bff, 65504.0)] {
            assert_eq!(half(b), v);
        }
    }

    /// The convolutions against the plain sums they stand for.
    #[test]
    fn the_matrix_products_are_the_convolutions() {
        let (c, o, h, w) = (3usize, 2usize, 6usize, 8usize);
        let num = |i: usize| ((i * 7919 % 101) as f32 - 50.0) / 25.0;
        let x = Picture { c, h, w, v: (0..c * h * w).map(num).collect() };
        let l = Layer { weight: (0..c * o * 25).map(|i| num(i + 13)).collect(), bias: vec![0.5, -1.0] };
        let y = conv(&x, &l, o);
        for oc in 0..o {
            for py in 0..h / 2 {
                for px in 0..w / 2 {
                    let mut s = l.bias[oc];
                    for ic in 0..c {
                        for i in 0..5 {
                            for j in 0..5 {
                                let (sy, sx) = ((py * 2 + i) as isize - 1, (px * 2 + j) as isize - 1);
                                if sy >= 0 && sx >= 0 && (sy as usize) < h && (sx as usize) < w {
                                    s += l.weight[(oc * c + ic) * 25 + i * 5 + j] * x.v[(ic * h + sy as usize) * w + sx as usize];
                                }
                            }
                        }
                    }
                    assert!((y.v[(oc * h / 2 + py) * w / 2 + px] - s).abs() < 1e-3);
                }
            }
        }
        let up = unconv(&x, &l, o);
        let mut want = vec![0.0f32; o * 4 * h * w];
        for (oc, plane) in want.chunks_exact_mut(4 * h * w).enumerate() {
            plane.fill(l.bias[oc]);
            for ic in 0..c {
                for (y, x_) in (0..h * w).map(|n| (n / w, n % w)) {
                    for (i, j) in (0..25).map(|n| (n / 5, n % 5)) {
                        let (ty, tx) = ((y * 2 + i) as isize - 1, (x_ * 2 + j) as isize - 1);
                        if ty >= 0 && tx >= 0 && (ty as usize) < 2 * h && (tx as usize) < 2 * w {
                            plane[ty as usize * 2 * w + tx as usize] += l.weight[(ic * o + oc) * 25 + i * 5 + j] * x.v[(ic * h + y) * w + x_];
                        }
                    }
                }
            }
        }
        assert!(up.v.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-3));
    }
}
