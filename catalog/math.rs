//! Elementary functions, the same to the last bit on every machine, which the C library's are not. `f32` ones go through doubles.
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, LOG10_E, PI};

/// 1.5 * 2^52. A number added to it is rounded to a whole one, which its low bits then hold.
const WHOLE: f64 = 6_755_399_441_055_744.0;
/// π/2 in parts whose products with a whole number are exact.
const TURN: [f64; 5] = [1.570_796_325_802_803, 9.920_935_739_593_517e-10, 5.721_188_709_663_575e-18, f64::from_bits(0x3a94_5c06_e000_0000), f64::from_bits(0x38cc_d129_024e_088a)];
const PIO2_LO: f64 = 6.123_233_995_736_766e-17;
const LN2_HI: f64 = 0.693_147_175_014_019;
const LN2_MID: f64 = 5.545_926_273_775_592e-9;
const LN2_LO: f64 = 2.319_046_813_846_299_6e-17;

#[inline(always)]
fn high(x: f64, mask: u64) -> f64 { f64::from_bits(x.to_bits() & mask) }
#[inline(always)]
fn halves(x: f64) -> (f64, f64) { let h = high(x, 0xffff_ffff_f800_0000); (h, x - h) }
#[inline(always)]
fn two_sum(a: f64, b: f64) -> (f64, f64) { let s = a + b; let v = s - a; (s, (a - (s - v)) + (b - v)) }

/// Single precision.
pub mod m32 {
    use super::*;

    #[inline]
    pub fn sin_cos(x: f32) -> (f32, f32) {
        if x.abs() < 2.441_406_2e-4 { return (x, 1.0) }
        let x = x as f64;
        let z = x * 0.636_619_772_367_581_4 + WHOLE;
        let (q, k) = (z - WHOLE, z.to_bits() as u32);
        let r = ((x - q * TURN[0]) - q * TURN[1]) - q * TURN[2];
        let z = r * r;
        let s = z * z * (-0.000_198_400_867_353_848_46 + z * 0.000_002_724_992_580_305_979) + (-0.166_666_666_638_552_9 + z * 0.008_333_331_874_710_208);
        let c = z * z * (-0.001_388_888_767_201_679 + z * (0.000_024_800_600_377_156_728 + z * -0.000_000_273_009_592_039_014_7)) + (-0.5 + z * 0.041_666_666_664_321_2);
        let (s, c) = (((r + (r * z) * s) as f32).to_bits(), ((1.0 + z * c) as f32).to_bits());
        let swap = (s ^ c) & 0u32.wrapping_sub(k & 1);
        (f32::from_bits(s ^ swap ^ (k & 2) << 30), f32::from_bits(c ^ swap ^ (k.wrapping_add(1) & 2) << 30))
    }
    #[inline]
    pub fn sin(x: f32) -> f32 { sin_cos(x).0 }
    #[inline]
    pub fn cos(x: f32) -> f32 { sin_cos(x).1 }
    #[inline]
    pub fn atan2(y: f32, x: f32) -> f32 { m64::atan2(y as f64, x as f64) as f32 }
    #[inline]
    pub fn asin(x: f32) -> f32 { m64::asin(x as f64) as f32 }
    #[inline]
    pub fn acos(x: f32) -> f32 { m64::acos(x as f64) as f32 }
    #[inline]
    pub fn hypot(x: f32, y: f32) -> f32 { let (x, y) = (x as f64, y as f64); (x * x + y * y).sqrt() as f32 }
    #[inline]
    pub fn pow(x: f32, y: f32) -> f32 { m64::pow(x as f64, y as f64) as f32 }
    #[inline]
    pub fn ln(x: f32) -> f32 { m64::ln(x as f64) as f32 }
    #[inline]
    pub fn log2(x: f32) -> f32 { m64::log2(x as f64) as f32 }
    #[inline]
    pub fn cbrt(x: f32) -> f32 { m64::cbrt(x as f64) as f32 }

    /// `e^x`. `W::exp` gives the same bits.
    #[inline]
    pub fn exp(x: f32) -> f32 {
        if x <= -87.336_545 { return m64::exp(x as f64) as f32 }
        if x > 88.72284 { return f32::INFINITY }
        let y = x * 1.442_695_02;
        let k = (if y < 0.0 { y - 0.5 } else { y + 0.5 }) as i32;
        let r = (x - k as f32 * 0.693_145_751_953_125) - k as f32 * 0.000_001_428_606_765_330_187;
        let z = r * r;
        let p = z * (z * (z * (r * 0.000_198_412_7 + 0.001_388_888_9) + (r * 0.008_333_333_3 + 0.041_666_668)) + (r * 0.166_666_67 + 0.5)) + (1.0 + r);
        if k > 127 { p * f32::from_bits(0x7f00_0000) * 2.0 } else { p * f32::from_bits(((k + 127) as u32) << 23) }
    }
}

/// Double precision.
pub mod m64 {
    use super::*;

    #[inline]
    fn sine(x: f64, y: f64) -> f64 {
        let z = x * x;
        let w = z * z;
        let q = (-0.166_666_666_666_666_3 + z * 0.008_333_333_333_322_118) + w * ((-0.000_198_412_698_295_895_4 + z * 2.755_731_362_138_567_6e-6)
            + w * (-2.505_074_776_285_035_5e-8 + z * 1.589_623_015_722_184_4e-10));
        let c = (x * z) * q;
        if y == 0.0 { x + c } else { x + (c + (y - (0.5 * z) * y)) }
    }
    #[inline]
    fn cosine(x: f64, y: f64) -> f64 {
        let z = x * x;
        let w = z * z;
        let s = (0.041_666_666_666_666_595 - z * 0.001_388_888_888_887_305_6) + w * ((2.480_158_728_885_170_4e-5 - z * 2.755_731_417_929_674e-7)
            + w * (2.087_570_084_197_473e-9 - z * 1.135_853_652_138_768_2e-11));
        let (h, p) = (0.5 * z, w * s);
        let a = 1.0 - h;
        let lo = (1.0 - a) - h;
        if y == 0.0 { a + (lo + p) } else { a + ((lo + p) - y * x) }
    }
    /// Quarter turns, and what is left of an angle under 2^26 in two parts.
    #[inline]
    fn reduce(x: f64) -> (u64, f64, f64) {
        if x.abs() < 0.785_398_163_397_448_2 { return (0, x, 0.0) }
        let y = x * 0.636_619_772_367_581_4;
        let q = (if y < 0.0 { y - 0.5 } else { y + 0.5 }).trunc();
        let k = (q + WHOLE).to_bits() & 3;
        let (h, e) = two_sum(x - q * TURN[0], -q * TURN[1]);
        if h.abs() >= 3.051_757_812_5e-5 {
            let c = (e - q * TURN[2]) - q * 1.644_625_693_632_425_8e-26;
            let r = h + c;
            return (k, r, c - (r - h));
        }
        let (h, e2) = two_sum(h, -q * TURN[2]);
        let (h, e3) = two_sum(h, -q * TURN[3]);
        let (h, e4) = two_sum(h, -q * TURN[4]);
        let (r, l) = two_sum(h, ((e + e2) + e3) + e4);
        (k, r, l)
    }
    #[inline]
    fn quarter(k: u64, r: f64, l: f64) -> f64 {
        let v = if k & 1 == 0 { sine(r, l) } else { cosine(r, l) };
        if k & 2 == 0 { v } else { -v }
    }
    pub fn sin(x: f64) -> f64 { let (k, r, l) = reduce(x); quarter(k, r, l) }
    pub fn cos(x: f64) -> f64 { let (k, r, l) = reduce(x); quarter(k + 1, r, l) }
    pub fn sin_cos(x: f64) -> (f64, f64) { let (k, r, l) = reduce(x); (quarter(k, r, l), quarter(k + 1, r, l)) }
    pub fn tan(x: f64) -> f64 { let (s, c) = sin_cos(x); s / c }

    #[inline]
    fn arc(z: f64, hi: f64, lo: f64) -> f64 {
        let w = z * z;
        let v = w * w;
        let s = w * (3.333_333_333_333_293e-1 + v * (1.428_571_427_250_346_6e-1 + v * (9.090_887_133_436_507e-2 + v * (6.661_073_137_387_531e-2
            + v * (4.976_877_994_615_932_4e-2 + v * 1.628_582_011_536_578_2e-2)))));
        let t = v * (-1.999_999_999_987_648_3e-1 + v * (-1.111_111_040_546_235_6e-1 + v * (-7.691_876_205_044_83e-2 + v * (-5.833_570_133_790_573_5e-2
            + v * -3.653_157_274_421_691_6e-2))));
        hi - ((z * (s + t) - lo) - z)
    }
    const HALF: (f64, f64) = (4.636_476_090_008_061e-1, 2.269_877_745_296_168_7e-17);
    const MORE: (f64, f64) = (9.827_937_232_473_29e-1, 1.390_331_103_123_099_8e-17);
    const LOW4: f64 = 3.061_616_997_868_383e-17;

    /// The arc of a tangent that is not negative.
    #[inline]
    fn atan(x: f64) -> f64 {
        if x < 0.4375 { if x < 3.725_290_298_461_914e-9 { x } else { arc(x, 0.0, 0.0) } }
        else if x < 0.6875 { arc((2.0 * x - 1.0) / (2.0 + x), HALF.0, HALF.1) }
        else if x < 1.1875 { arc((x - 1.0) / (x + 1.0), FRAC_PI_4, LOW4) }
        else if x < 2.4375 { arc((x - 1.5) / (1.0 + 1.5 * x), MORE.0, MORE.1) }
        else { arc(-1.0 / x, FRAC_PI_2, PIO2_LO) }
    }
    pub fn atan2(y: f64, x: f64) -> f64 {
        let (a, b) = (x.abs(), y.abs());
        let arc = if a == 0.0 { if b == 0.0 { if x.is_sign_negative() { PI } else { 0.0 } } else { FRAC_PI_2 } }
        else if x < 0.0 { if b > a { FRAC_PI_2 + (atan(a / b) + PIO2_LO) } else { PI - (atan(b / a) - 2.0 * PIO2_LO) } }
        else if b < a * 0.4375 {
            if b < a * 3.725_290_298_461_914e-9 { b / a } else {
                let inverse = 1.0 / a;
                let q = b * inverse;
                let (p, (qh, ql), (ah, al)) = (q * a, halves(q), halves(a));
                let low = (((qh * ah - p) + qh * al) + ql * ah) + ql * al;
                arc(q, 0.0, ((b - p) - low) * inverse * (1.0 - q * q))
            }
        }
        else if b < a * 0.6875 { arc((2.0 * b - a) / (2.0 * a + b), HALF.0, HALF.1) }
        else if b < a * 1.1875 { arc((b - a) / (a + b), FRAC_PI_4, LOW4) }
        else if b < a * 2.4375 { arc(((b - a) - 0.5 * a) / (a + 1.5 * b), MORE.0, MORE.1) }
        else if b >= a * 7.378_697_629_483_821e19 { FRAC_PI_2 }
        else { arc(-a / b, FRAC_PI_2, PIO2_LO) };
        arc.copysign(y)
    }

    #[inline]
    fn rational(t: f64) -> f64 {
        let p = t * (1.666_666_666_666_666_6e-1 + t * (-3.255_658_186_224_009e-1 + t * (2.012_125_321_348_629_3e-1 + t * (-4.005_553_450_067_941e-2
            + t * (7.915_349_942_898_145e-4 + t * 3.479_331_075_960_212e-5)))));
        p / (1.0 + t * (-2.403_394_911_734_414_2 + t * (2.020_945_760_233_505_7 + t * (-6.882_839_716_054_533e-1 + t * 7.703_815_055_590_194e-2))))
    }
    /// The root of `t` in two parts.
    #[inline]
    fn root(t: f64) -> (f64, f64, f64) { let s = t.sqrt(); let d = high(s, 0xffff_ffff_0000_0000); (s, d, (t - d * d) / (s + d)) }
    pub fn asin(x: f64) -> f64 {
        let a = x.abs();
        if a >= 1.0 { return if a == 1.0 { FRAC_PI_2.copysign(x) } else { f64::NAN } }
        if a < 0.5 { return if a < 7.450_580_596_923_828e-9 { x } else { x + x * rational(x * x) } }
        let t = 0.5 * (1.0 - a);
        let (s, d, c) = root(t);
        (FRAC_PI_4 - ((2.0 * s * rational(t) - (PIO2_LO - 2.0 * c)) - (FRAC_PI_4 - 2.0 * d))).copysign(x)
    }
    pub fn acos(x: f64) -> f64 {
        let a = x.abs();
        if a >= 1.0 { return if a > 1.0 { f64::NAN } else if x > 0.0 { 0.0 } else { PI } }
        if a < 0.5 { return FRAC_PI_2 - (x - (PIO2_LO - x * rational(x * x))) }
        let t = 0.5 * (1.0 - a);
        let (s, d, c) = root(t);
        let w = rational(t) * s + c;
        if x < 0.0 { 2.0 * (FRAC_PI_2 - (d + (w - PIO2_LO))) } else { 2.0 * (d + w) }
    }

    pub fn hypot(x: f64, y: f64) -> f64 {
        let (x, y) = (x.abs(), y.abs());
        let (a, b) = if x >= y { (x, y) } else { (y, x) };
        if a.to_bits() - b.to_bits() > 0x0350_0000_0000_0000 { return a }
        if a == 0.0 { return 0.0 }
        let ((ah, al), (bh, bl)) = (halves(a), halves(b));
        let (p, q) = (ah * ah, bh * bh);
        let hi = p + q;
        let lo = (q - (hi - p)) + (al * (a + ah) + bl * (b + bh));
        let r = (hi + lo).sqrt();
        let (rh, rl) = halves(r);
        r + (((hi - rh * rh) + lo) - rl * (r + rh)) / (2.0 * r)
    }

    /// The power of two of a number, and the logarithm of the rest in two parts.
    #[inline(always)]
    fn parts(x: f64) -> (f64, f64, f64) {
        let u = x.to_bits();
        let v = u.wrapping_add(0x0009_5f61_9980_c432);
        let m = f64::from_bits(u.wrapping_sub(v.wrapping_sub(0x3ff0_0000_0000_0000) & 0xfff0_0000_0000_0000));
        let f = m - 1.0;
        let h = 0.5 * f * f;
        let s = f / (m + 1.0);
        let z = s * s;
        let (z2, z4) = (z * z, z * z * (z * z));
        let p = ((0.3333333333333333 + z * 0.2) + z2 * (0.14285714285714285 + z * 0.1111111111111111)) + z4 * (((0.09090909090909091 + z * 0.07692307692307693)
            + z2 * (0.06666666666666667 + z * 0.058823529411764705)) + z4 * (0.05263157894736842 + z * 0.047619047619047616));
        let hi = high(f - h, 0xffff_ffff_0000_0000);
        ((v >> 52) as f64 - 1023.0, hi, (f - hi) - h + s * (h + 2.0 * z * p))
    }
    #[inline]
    fn defined(x: f64) -> bool { x >= f64::MIN_POSITIVE && x < f64::INFINITY }
    #[inline]
    fn edge(x: f64) -> f64 { if x == f64::INFINITY { x } else if x.abs() < f64::MIN_POSITIVE { f64::NEG_INFINITY } else { f64::NAN } }
    pub fn ln(x: f64) -> f64 {
        if !defined(x) { return edge(x) }
        let (k, hi, lo) = parts(x);
        (k * LN2_HI) + ((k * LN2_MID + k * LN2_LO) + (lo + hi))
    }
    pub fn log2(x: f64) -> f64 {
        if !defined(x) { return edge(x) }
        const INVERSE: (f64, f64) = (f64::from_bits(0x3ff7_1547_6520_0000), f64::from_bits(0x3de7_05fc_2eef_a200));
        let (k, hi, lo) = parts(x);
        let v = hi * INVERSE.0;
        let w = k + v;
        (((lo + hi) * INVERSE.1 + lo * INVERSE.0) + ((k - w) + v)) + w
    }
    pub fn log10(x: f64) -> f64 { ln(x) * LOG10_E }

    /// `2^k * e^(w - t)`, where `z` holds `k` in its low bits.
    #[inline(always)]
    fn raise(w: f64, t: f64, z: f64) -> f64 {
        let r = w - t;
        let z1 = r * r;
        let z2 = z1 * z1;
        let lo = z1 * ((0.5 + r * 0.166_666_666_666_666_69) + z1 * (0.041_666_666_666_666_664 + r * 0.008_333_333_333_330_063));
        let hi = z2 * (z1 * ((0.001_388_888_888_888_655_4 + r * 0.000_198_412_698_630_480_88) + z1 * (0.000_024_801_587_317_140_55 + r * 0.000_002_755_726_846_858_861))
            + z2 * z1 * ((0.000_000_275_572_829_756_853_6 + r * 0.000_000_025_100_381_408_718_377) + z1 * 0.000_000_002_091_123_371_180_266));
        let s = 1.0 + w;
        let p = s + (((1.0 - s) + w) + ((lo + hi) - t));
        let k = z.to_bits().wrapping_sub(0x4338_0000_0000_0000) as i64;
        let two = |k: i64| f64::from_bits(((k + 1023) as u64) << 52);
        if (-1022..=1023).contains(&k) { p * two(k) } else { let half = k.clamp(-1022, 1023); two(half) * (p * two(k - half)) }
    }
    pub fn exp(x: f64) -> f64 {
        if x > 709.782_712_893_384 { return f64::INFINITY }
        if x < -745.133_219_101_941_2 { return 0.0 }
        let z = x * 1.442_695_040_888_963_4 + WHOLE;
        let k = z - WHOLE;
        raise(x - k * LN2_HI, k * (LN2_MID + LN2_LO), z)
    }
    pub fn exp2(x: f64) -> f64 {
        if x >= 1024.0 { return f64::INFINITY }
        if x <= -1075.0 { return 0.0 }
        let z = x + WHOLE;
        raise((x - (z - WHOLE)) * 0.693_147_180_559_945_3, 0.0, z)
    }
    /// Of a number that is not negative.
    pub fn pow(x: f64, y: f64) -> f64 { if y == 0.0 { 1.0 } else { exp2(y * log2(x)) } }

    pub fn cbrt(x: f64) -> f64 {
        if x == 0.0 || !x.is_finite() { return x }
        let a = x.abs();
        let mut y = f64::from_bits(a.to_bits() / 3 + 0x2aa0_0000_0000_0000);
        for _ in 0..4 { y += (a / (y * y) - y) * 0.333_333_333_333_333_3 }
        y.copysign(x)
    }
}
