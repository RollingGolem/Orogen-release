//! Vectors in registers. Every formula fixes its order of operations, because models and tiles are hashed.
use super::math::m32;
use std::arch::x86_64::*;
use std::mem::transmute;
use std::ops::*;

macro_rules! lanes {
    ($($(#[$doc:meta])* $T:ident($R:ident) $n:literal $s:ident: $splat:ident $min:ident $max:ident; $($Op:ident $op:ident $f:ident),*;)*) => {$(
        $(#[$doc])* #[derive(Clone, Copy)] #[repr(transparent)]
        pub struct $T(pub $R);
        impl $T {
            pub const ZERO: Self = Self::of([0 as $s; $n]);
            #[inline(always)] pub const fn of(a: [$s; $n]) -> Self { unsafe { transmute(a) } }
            #[inline(always)] pub const fn array(self) -> [$s; $n] { unsafe { transmute(self) } }
            #[inline(always)] pub fn all(a: $s) -> Self { unsafe { Self($splat(a)) } }
            #[inline(always)] pub fn lane(self, k: usize) -> $s { self.array()[k] }
            /// The first lanes of a slice.
            #[inline(always)] pub fn load(a: &[$s]) -> Self { Self::of(*a.first_chunk().unwrap()) }
            #[inline(always)] pub fn store(self, a: &mut [$s]) { *a.first_chunk_mut().unwrap() = self.array() }
            /// Where either is no number, the lane of `b`.
            #[inline(always)] pub fn min(self, b: Self) -> Self { unsafe { Self($min(self.0, b.0)) } }
            #[inline(always)] pub fn max(self, b: Self) -> Self { unsafe { Self($max(self.0, b.0)) } }
        }
        impl Default for $T { #[inline(always)] fn default() -> Self { Self::ZERO } }
        impl std::fmt::Debug for $T { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { self.array().fmt(f) } }
        $(
            impl $Op for $T { type Output = Self; #[inline(always)] fn $op(self, b: Self) -> Self { unsafe { Self($f(self.0, b.0)) } } }
        )*
        impl AddAssign for $T { #[inline(always)] fn add_assign(&mut self, b: Self) { *self = *self + b } }
        impl SubAssign for $T { #[inline(always)] fn sub_assign(&mut self, b: Self) { *self = *self - b } }
    )*};
}
/// Operators with one number for all lanes.
macro_rules! scaled {
    ($($T:ident $s:ident: $($Op:ident $op:ident)*;)*) => {$(
        $(
            impl $Op<$s> for $T { type Output = $T; #[inline(always)] fn $op(self, b: $s) -> $T { self.$op($T::all(b)) } }
            impl $Op<$T> for $s { type Output = $T; #[inline(always)] fn $op(self, b: $T) -> $T { $T::all(self).$op(b) } }
        )*
        impl MulAssign<$s> for $T { #[inline(always)] fn mul_assign(&mut self, b: $s) { *self = *self * b } }
        impl Neg for $T { type Output = $T; #[inline(always)] fn neg(self) -> $T { $T::of(self.array().map(|x| -x)) } }
    )*};
}

lanes! {
    /// A three-vector whose fourth lane is zero and stays so under `+ - *` and scaling, or a four-vector, or a quaternion.
    V(__m128) 4 f32: _mm_set1_ps _mm_min_ps _mm_max_ps; Add add _mm_add_ps, Sub sub _mm_sub_ps, Mul mul _mm_mul_ps, Div div _mm_div_ps;
    /// A three-vector of doubles, for positions in the world. The fourth lane is zero.
    D(__m256d) 4 f64: _mm256_set1_pd _mm256_min_pd _mm256_max_pd; Add add _mm256_add_pd, Sub sub _mm256_sub_pd, Mul mul _mm256_mul_pd;
    /// Eight numbers at a time.
    W(__m256) 8 f32: _mm256_set1_ps _mm256_min_ps _mm256_max_ps; Add add _mm256_add_ps, Sub sub _mm256_sub_ps, Mul mul _mm256_mul_ps, Div div _mm256_div_ps;
    /// Eight whole numbers, which wrap.
    I(__m256i) 8 i32: _mm256_set1_epi32 _mm256_min_epi32 _mm256_max_epi32; Add add _mm256_add_epi32, Sub sub _mm256_sub_epi32, Mul mul _mm256_mullo_epi32,
        BitAnd bitand _mm256_and_si256, BitOr bitor _mm256_or_si256;
}
scaled! { V f32: Mul mul Div div; D f64: Mul mul; W f32: Add add Sub sub Mul mul Div div; }

#[inline(always)]
pub const fn v3(x: f32, y: f32, z: f32) -> V { V::of([x, y, z, 0.0]) }
#[inline(always)]
pub const fn v4(x: f32, y: f32, z: f32, w: f32) -> V { V::of([x, y, z, w]) }
#[inline(always)]
pub const fn d3(x: f64, y: f64, z: f64) -> D { D::of([x, y, z, 0.0]) }

impl From<[f32; 3]> for V { #[inline(always)] fn from(a: [f32; 3]) -> V { v3(a[0], a[1], a[2]) } }
impl PartialEq for V { #[inline(always)] fn eq(&self, b: &V) -> bool { self.xyz() == b.xyz() } }

impl V {
    pub const ONE: V = V::splat(1.0);
    pub const X: V = v3(1.0, 0.0, 0.0);
    pub const Y: V = v3(0.0, 1.0, 0.0);
    pub const Z: V = v3(0.0, 0.0, 1.0);
    pub const MIN: V = V::splat(f32::MIN);
    pub const MAX: V = V::splat(f32::MAX);

    /// The first three lanes; `all` fills four.
    #[inline(always)] pub const fn splat(a: f32) -> V { v3(a, a, a) }
    #[inline(always)] pub fn x(self) -> f32 { self.lane(0) }
    #[inline(always)] pub fn y(self) -> f32 { self.lane(1) }
    #[inline(always)] pub fn z(self) -> f32 { self.lane(2) }
    #[inline(always)] pub fn w(self) -> f32 { self.lane(3) }
    #[inline(always)] pub fn xyz(self) -> [f32; 3] { let p = self.array(); [p[0], p[1], p[2]] }
    #[inline(always)] pub fn with_x(self, x: f32) -> V { v3(x, self.y(), self.z()) }
    #[inline(always)] pub fn with_z(self, z: f32) -> V { v3(self.x(), self.y(), z) }
    #[inline(always)] pub fn xy(self) -> V { self.with_z(0.0) }
    #[inline(always)] pub fn extend(self, w: f32) -> V { v4(self.x(), self.y(), self.z(), w) }
    #[inline(always)] pub fn truncate(self) -> V { self.with_z(self.z()) }

    #[inline(always)] fn yzx(self) -> V { unsafe { V(_mm_shuffle_ps::<0b11_00_10_01>(self.0, self.0)) } }
    #[inline(always)] pub fn dot(self, b: V) -> f32 { let p = (self * b).array(); p[0] + p[1] + p[2] }
    #[inline(always)] pub fn cross(self, b: V) -> V { (self * b.yzx() - b * self.yzx()).yzx() }
    #[inline(always)] pub fn length_squared(self) -> f32 { self.dot(self) }
    #[inline(always)] pub fn length(self) -> f32 { self.dot(self).sqrt() }
    #[inline(always)] pub fn distance(self, b: V) -> f32 { (self - b).length() }
    #[inline(always)] pub fn distance_squared(self, b: V) -> f32 { (self - b).length_squared() }
    #[inline(always)] pub fn normalize(self) -> V { self * (1.0 / self.length()) }
    #[inline(always)] pub fn try_normalize(self) -> Option<V> { let r = 1.0 / self.length(); (r > 0.0 && r < f32::INFINITY).then(|| self * r) }
    #[inline(always)] pub fn normalize_or(self, fallback: V) -> V { self.try_normalize().unwrap_or(fallback) }
    #[inline(always)] pub fn normalize_or_zero(self) -> V { self.normalize_or(V::ZERO) }
    #[inline(always)] pub fn lerp(self, b: V, t: f32) -> V { self * (1.0 - t) + b * t }
    #[inline(always)] pub fn midpoint(self, b: V) -> V { (self + b) * 0.5 }
    #[inline(always)] pub fn clamp(self, low: V, high: V) -> V { self.max(low).min(high) }
    #[inline(always)] pub fn abs(self) -> V { unsafe { V(_mm_andnot_ps(_mm_set1_ps(-0.0), self.0)) } }
    #[inline(always)] pub fn floor(self) -> V { unsafe { V(_mm_floor_ps(self.0)) } }
    /// Halves go away from zero.
    #[inline(always)] pub fn round(self) -> V { V::of(self.array().map(f32::round)) }
    #[inline(always)] pub fn recip(self) -> V { v3(1.0 / self.x(), 1.0 / self.y(), 1.0 / self.z()) }
    #[inline(always)] pub fn max_element(self) -> f32 { let p = self.array(); let m = if p[1] > p[2] { p[1] } else { p[2] }; if p[0] > m { p[0] } else { m } }
    #[inline(always)] pub fn clamp_length_max(self, most: f32) -> V { let square = self.length_squared(); if square > most * most { most * (self / square.sqrt()) } else { self } }
    #[inline(always)] pub fn reject_from_normalized(self, b: V) -> V { self - b * self.dot(b) }
    /// A unit vector square to this one.
    #[inline(always)]
    pub fn any_orthonormal_vector(self) -> V {
        let p = self.array();
        let sign = p[2].signum();
        let k = -1.0 / (sign + p[2]);
        v3(p[0] * p[1] * k, sign + p[1] * p[1] * k, -p[1])
    }

    // Unit quaternions as x, y, z, w.
    #[inline(always)] pub fn axis_angle(axis: V, angle: f32) -> V { let (s, c) = m32::sin_cos(angle * 0.5); (axis * s).extend(c) }
    #[inline(always)] pub fn rotation_x(angle: f32) -> V { V::axis_angle(V::X, angle) }
    #[inline(always)] pub fn rotation_y(angle: f32) -> V { V::axis_angle(V::Y, angle) }
    #[inline(always)] pub fn rotation_z(angle: f32) -> V { V::axis_angle(V::Z, angle) }
    /// The turn `b`, then this one.
    pub fn after(self, b: V) -> V {
        let (q, r) = (self.array(), b.array());
        let x = v4(r[3], r[2], r[1], r[0]) * q[0] * v4(1.0, -1.0, 1.0, -1.0);
        let y = v4(r[2], r[3], r[0], r[1]) * q[1] * v4(1.0, 1.0, -1.0, -1.0);
        let z = v4(r[1], r[0], r[3], r[2]) * q[2] * v4(-1.0, 1.0, 1.0, -1.0);
        (b * q[3] + x) + (y + z)
    }
    /// The vector `a` turned by this.
    pub fn turn(self, a: V) -> V {
        let (w, b) = (self.w(), self.truncate());
        a * (w * w - b.dot(b)) + b * (a.dot(b) * 2.0) + b.cross(a) * (w * 2.0)
    }
}

impl D {
    #[inline(always)] pub fn x(self) -> f64 { self.lane(0) }
    #[inline(always)] pub fn y(self) -> f64 { self.lane(1) }
    #[inline(always)] pub fn z(self) -> f64 { self.lane(2) }
    #[inline(always)] pub fn xyz(self) -> [f64; 3] { let p = self.array(); [p[0], p[1], p[2]] }
    #[inline(always)] pub fn single(self) -> V { unsafe { V(_mm256_cvtpd_ps(self.0)) } }
    #[inline(always)] pub fn dot(self, b: D) -> f64 { let p = (self * b).array(); p[0] + p[1] + p[2] }
    #[inline(always)]
    pub fn cross(self, b: D) -> D { let (p, q) = (self.array(), b.array()); d3(p[1] * q[2] - q[1] * p[2], p[2] * q[0] - q[2] * p[0], p[0] * q[1] - q[0] * p[1]) }
    #[inline(always)] pub fn length_squared(self) -> f64 { self.dot(self) }
    #[inline(always)] pub fn length(self) -> f64 { self.dot(self).sqrt() }
    #[inline(always)] pub fn normalize(self) -> D { self * (1.0 / self.length()) }
    #[inline(always)] pub fn abs(self) -> D { D::of(self.array().map(f64::abs)) }
}
impl From<V> for D { #[inline(always)] fn from(a: V) -> D { unsafe { D(_mm256_cvtps_pd(a.0)) } } }

/// Rotation, scale and translation in three dimensions.
#[derive(Clone, Copy)]
pub struct Affine { pub x: V, pub y: V, pub z: V, pub at: V }
impl Affine {
    pub const NONE: Affine = Affine { x: V::X, y: V::Y, z: V::Z, at: V::ZERO };
    #[inline(always)] pub fn vector(&self, p: V) -> V { self.x * p.x() + self.y * p.y() + self.z * p.z() }
    #[inline(always)] pub fn point(&self, p: V) -> V { self.x * p.x() + self.y * p.y() + self.z * p.z() + self.at }
    /// `b`, then this.
    pub fn after(&self, b: &Affine) -> Affine { Affine { x: self.vector(b.x), y: self.vector(b.y), z: self.vector(b.z), at: self.vector(b.at) + self.at } }
    pub fn determinant(&self) -> f32 { self.z.dot(self.x.cross(self.y)) }
}

/// Which of eight lanes something holds for.
#[derive(Clone, Copy)]
pub struct M(pub __m256);
impl Default for M { #[inline(always)] fn default() -> M { M::all_of(false) } }
impl BitAnd for M { type Output = M; #[inline(always)] fn bitand(self, b: M) -> M { unsafe { M(_mm256_and_ps(self.0, b.0)) } } }
impl BitOr for M { type Output = M; #[inline(always)] fn bitor(self, b: M) -> M { unsafe { M(_mm256_or_ps(self.0, b.0)) } } }
impl Not for M { type Output = M; #[inline(always)] fn not(self) -> M { unsafe { M(_mm256_xor_ps(self.0, M::all_of(true).0)) } } }
impl M {
    #[inline(always)] pub fn all_of(on: bool) -> M { unsafe { M(_mm256_castsi256_ps(_mm256_set1_epi32(-(on as i32)))) } }
    #[inline(always)] pub fn of(a: [bool; 8]) -> M { unsafe { M(_mm256_castsi256_ps(I::of(a.map(|on| -(on as i32))).0)) } }
    /// A bit for each lane.
    #[inline(always)] pub fn bits(self) -> u32 { unsafe { _mm256_movemask_ps(self.0) as u32 } }
    #[inline(always)] pub fn any(self) -> bool { self.bits() != 0 }
    #[inline(always)] pub fn every(self) -> bool { self.bits() == 255 }
    #[inline(always)] pub fn lane(self, k: usize) -> bool { self.bits() >> k & 1 != 0 }
    /// Lanes of `a` where it holds, of `b` elsewhere.
    #[inline(always)] pub fn pick(self, a: W, b: W) -> W { unsafe { W(_mm256_blendv_ps(b.0, a.0, self.0)) } }
    #[inline(always)] pub fn choose(self, a: I, b: I) -> I { unsafe { I(_mm256_castps_si256(_mm256_blendv_ps(_mm256_castsi256_ps(b.0), _mm256_castsi256_ps(a.0), self.0))) } }
}

/// What comparisons and `W`'s own limits take: eight lanes, or one number for all of them.
pub trait Lanes { fn wide(self) -> W; }
impl Lanes for W { #[inline(always)] fn wide(self) -> W { self } }
impl Lanes for f32 { #[inline(always)] fn wide(self) -> W { W::all(self) } }

impl W {
    #[inline(always)] pub fn lt(self, b: impl Lanes) -> M { unsafe { M(_mm256_cmp_ps::<_CMP_LT_OQ>(self.0, b.wide().0)) } }
    #[inline(always)] pub fn le(self, b: impl Lanes) -> M { unsafe { M(_mm256_cmp_ps::<_CMP_LE_OQ>(self.0, b.wide().0)) } }
    #[inline(always)] pub fn gt(self, b: impl Lanes) -> M { b.wide().lt(self) }
    #[inline(always)] pub fn ge(self, b: impl Lanes) -> M { b.wide().le(self) }
    #[inline(always)] pub fn is(self, b: impl Lanes) -> M { unsafe { M(_mm256_cmp_ps::<_CMP_EQ_OQ>(self.0, b.wide().0)) } }
    #[inline(always)] pub fn first(self) -> f32 { self.lane(0) }
    /// `W::of` of what `f` gives for each lane.
    #[inline(always)] pub fn each(f: impl FnMut(usize) -> f32) -> W { W::of(std::array::from_fn(f)) }
    #[inline(always)] pub fn atleast(self, least: f32) -> W { self.max(W::all(least)) }
    #[inline(always)] pub fn atmost(self, most: f32) -> W { self.min(W::all(most)) }
    #[inline(always)] pub fn clamp(self, low: f32, high: f32) -> W { self.atleast(low).atmost(high) }
    #[inline(always)] pub fn unit(self) -> W { self.clamp(0.0, 1.0) }
    /// From 0 at `low` to 1 at `high`.
    #[inline(always)] pub fn ramp(self, low: impl Lanes, high: impl Lanes) -> W { let low = low.wide(); ((self - low) / (high.wide() - low)).unit() }
    /// A smoothed `ramp`.
    #[inline(always)] pub fn step(self, low: f32, high: f32) -> W { let t = self.ramp(low, high); t * t * (3.0 - 2.0 * t) }
    /// `self * b + c`, rounded once.
    #[inline(always)] pub fn fma(self, b: W, c: W) -> W { unsafe { W(_mm256_fmadd_ps(self.0, b.0, c.0)) } }
    #[inline(always)] pub fn sqrt(self) -> W { unsafe { W(_mm256_sqrt_ps(self.0)) } }
    #[inline(always)] pub fn abs(self) -> W { unsafe { W(_mm256_andnot_ps(_mm256_set1_ps(-0.0), self.0)) } }
    #[inline(always)] pub fn floor(self) -> W { unsafe { W(_mm256_floor_ps(self.0)) } }
    #[inline(always)] pub fn ceil(self) -> W { unsafe { W(_mm256_ceil_ps(self.0)) } }
    /// To the nearest whole number, halves up.
    #[inline(always)] pub fn round(self) -> W { let whole = self.floor(); (self - whole).ge(0.5).pick(whole + 1.0, whole) }
    /// Towards zero, as whole numbers.
    #[inline(always)] pub fn int(self) -> I { unsafe { I(_mm256_cvttps_epi32(self.0)) } }
    /// Lanes added in their order.
    #[inline(always)] pub fn sum(self) -> f32 { let a = self.array(); a[1..].iter().fold(a[0], |s, x| s + x) }
    #[inline(always)] pub fn least(self) -> f32 { self.array().into_iter().reduce(|a, x| if x < a { x } else { a }).unwrap() }
    #[inline(always)] pub fn most(self) -> f32 { self.array().into_iter().reduce(|a, x| if x > a { x } else { a }).unwrap() }
    /// `m32::exp` of numbers up to 88, bit for bit, but 0 from -87.3 down.
    #[inline(always)]
    pub fn exp(self) -> W {
        let y = self * 1.442_695_02;
        let n = (y + y.lt(0.0).pick(W::all(-0.5), W::all(0.5))).int();
        let k = n.float();
        let r = (self - k * 0.693_145_751_953_125) - k * 0.000_001_428_606_765_330_187;
        let z = r * r;
        let tail = z * (r * 0.000_198_412_7 + 0.001_388_888_9) + (r * 0.008_333_333_3 + 0.041_666_668);
        let p = z * (z * tail + (r * 0.166_666_67 + 0.5)) + (1.0 + r);
        self.le(-87.336_545).pick(W::ZERO, p * (n + I::all(127)).shl::<23>().reals())
    }
}

impl I {
    #[inline(always)] pub fn float(self) -> W { unsafe { W(_mm256_cvtepi32_ps(self.0)) } }
    /// The floats that have these bits.
    #[inline(always)] pub fn reals(self) -> W { unsafe { W(_mm256_castsi256_ps(self.0)) } }
    #[inline(always)] pub fn shl<const N: i32>(self) -> I { unsafe { I(_mm256_slli_epi32::<N>(self.0)) } }
    #[inline(always)] pub fn gt(self, b: I) -> M { unsafe { M(_mm256_castsi256_ps(_mm256_cmpgt_epi32(self.0, b.0))) } }
    #[inline(always)] pub fn is(self, b: I) -> M { unsafe { M(_mm256_castsi256_ps(_mm256_cmpeq_epi32(self.0, b.0))) } }
    /// Eight 16-bit numbers from little-endian bytes.
    #[inline(always)] pub fn shorts(a: &[u8]) -> I { unsafe { I(_mm256_cvtepi16_epi32(transmute::<[u8; 16], __m128i>(*a.first_chunk().unwrap()))) } }
}
