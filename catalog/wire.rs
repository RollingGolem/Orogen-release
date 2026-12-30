//! Constants and records that the engine, the GPU layer in C and the shaders share, declared once.

/// Public constants, and a list of them all by name.
macro_rules! consts {
    ($ALL:ident: $($(#[$doc:meta])* $NAME:ident: $T:ty = $value:expr;)*) => {
        $($(#[$doc])* #[allow(dead_code)] pub const $NAME: $T = $value;)*
        #[allow(dead_code)] pub static $ALL: &[(&str, &(dyn std::fmt::Debug + Sync))] = &[$((stringify!($NAME), &$NAME)),*];
    };
}
/// Structs that C and Slang mirror. `as` overrides a field's Slang type: `"float[]"` keeps a vector as scalars.
macro_rules! records {
    ($ALL:ident: $($(#[$doc:meta])* $Name:ident { $($(#[$note:meta])* $field:ident: $T:tt $(as $slang:literal)?),* $(,)? })*) => {
        $($(#[$doc])* #[repr(C)] #[derive(Clone, Copy, Default, Debug)] pub struct $Name { $($(#[$note])* pub $field: $T),* })*
        #[allow(dead_code)] pub static $ALL: &[$crate::catalog::wire::Record] = &[$($crate::catalog::wire::Record { name: stringify!($Name), bytes: size_of::<$Name>(),
            fields: &[$((stringify!($field), <$T as $crate::catalog::wire::Shape>::SHAPE, concat!($($slang)?))),*] }),*];
    };
}
pub(crate) use {consts, records};

pub struct Record { pub name: &'static str, pub bytes: usize, pub fields: &'static [(&'static str, (&'static str, usize, usize), &'static str)] }

/// The scalar of a field in Slang, how many make a vector, and how many vectors an array of them has, or 0.
pub trait Shape { const SHAPE: (&'static str, usize, usize); }
impl Shape for f32 { const SHAPE: (&'static str, usize, usize) = ("float", 1, 0); }
impl Shape for u32 { const SHAPE: (&'static str, usize, usize) = ("uint", 1, 0); }
impl Shape for i32 { const SHAPE: (&'static str, usize, usize) = ("int", 1, 0); }
impl<T: Shape, const N: usize> Shape for [T; N] {
    const SHAPE: (&'static str, usize, usize) = if T::SHAPE.1 == 1 { (T::SHAPE.0, N, 0) } else { (T::SHAPE.0, T::SHAPE.1, N) };
}

impl Record {
    /// Panics where Slang would place a field elsewhere than C does.
    pub fn slang(&self) -> String {
        let (mut out, mut at, mut widest) = (format!("struct {} {{\n", self.name), 0, 4);
        for (field, (scalar, width, count), named) in self.fields {
            let scalars = width * count.max(&1);
            let (scalar, width, count) = match *named { "" => (*scalar, *width, *count), "float[]" => ("float", 1, scalars), "int2" => ("int", 2, 0), other => (other, 1, 0) };
            let align = [4, 4, 8, 16, 16][width];
            assert!(at % align == 0 && (count == 0 || width != 3), "Slang would align {}.{field} past byte {at}", self.name);
            (at, widest) = (at + 4 * scalars, widest.max(align));
            let mut parts = field.split('_');
            let camel = parts.next().unwrap().to_string() + &parts.map(|p| p[..1].to_uppercase() + &p[1..]).collect::<String>();
            let (wide, many) = (if width > 1 { width.to_string() } else { String::new() }, if count > 0 { format!("[{count}]") } else { String::new() });
            out += &format!("    {scalar}{wide} {camel}{many};\n");
        }
        assert!(at % widest == 0 && at == self.bytes, "Slang rounds the {at} bytes of {} up to its alignment", self.name);
        out + "};\n\n"
    }
}
