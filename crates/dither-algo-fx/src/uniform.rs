//! The parameter structs every effect shares with its WGSL module.
//!
//! Each effect's parameters are one Rust struct, declared with [`uniform!`](crate::uniform!), which
//! also derives a description of its fields. The CPU reference reads the struct directly; the GPU
//! gets [`Uniform::to_bytes`], laid out by the WGSL rules for the uniform address space. The tests
//! check the description against the struct naga reflects from the shader, so the two cannot drift.

/// A WGSL scalar or vector type a uniform field may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ty {
    F32,
    U32,
    I32,
    Vec2F,
    Vec2U,
    Vec2I,
    Vec3F,
    Vec4F,
    Vec4U,
}

impl Ty {
    pub const fn size(self) -> u32 {
        match self {
            Self::F32 | Self::U32 | Self::I32 => 4,
            Self::Vec2F | Self::Vec2U | Self::Vec2I => 8,
            Self::Vec3F => 12,
            Self::Vec4F | Self::Vec4U => 16,
        }
    }

    /// Alignment by the WGSL memory layout rules: a `vec3` aligns like a `vec4`.
    pub const fn align(self) -> u32 {
        match self {
            Self::F32 | Self::U32 | Self::I32 => 4,
            Self::Vec2F | Self::Vec2U | Self::Vec2I => 8,
            Self::Vec3F | Self::Vec4F | Self::Vec4U => 16,
        }
    }

    pub const fn wgsl(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::U32 => "u32",
            Self::I32 => "i32",
            Self::Vec2F => "vec2<f32>",
            Self::Vec2U => "vec2<u32>",
            Self::Vec2I => "vec2<i32>",
            Self::Vec3F => "vec3<f32>",
            Self::Vec4F => "vec4<f32>",
            Self::Vec4U => "vec4<u32>",
        }
    }
}

/// The type of a uniform field: one value, or a fixed-size array of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldType {
    One(Ty),
    /// In the uniform address space array elements are 16-byte aligned, so only `vec4` arrays are
    /// tightly packed; the shaders use nothing else.
    Array(Ty, u32),
}

const fn round_up(value: u32, align: u32) -> u32 {
    value.div_ceil(align) * align
}

impl FieldType {
    pub const fn align(self) -> u32 {
        match self {
            Self::One(t) => t.align(),
            Self::Array(t, _) => round_up(t.align(), 16),
        }
    }

    pub const fn size(self) -> u32 {
        match self {
            Self::One(t) => t.size(),
            Self::Array(t, n) => round_up(t.size(), round_up(t.align(), 16)) * n,
        }
    }
}

/// One field of a uniform struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Field {
    pub name: &'static str,
    pub ty: FieldType,
}

/// Where a field sits in the struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Member {
    pub name: &'static str,
    pub ty: FieldType,
    pub offset: u32,
    pub size: u32,
}

/// The layout of a uniform struct: its members in order and its size, as WGSL computes them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Layout {
    pub name: &'static str,
    pub members: Vec<Member>,
    pub align: u32,
    pub size: u32,
}

impl Layout {
    pub fn of(name: &'static str, fields: &[Field]) -> Self {
        let mut offset = 0;
        let mut align = 1;
        let members = fields
            .iter()
            .map(|f| {
                let member = Member {
                    name: f.name,
                    ty: f.ty,
                    offset: round_up(offset, f.ty.align()),
                    size: f.ty.size(),
                };
                offset = member.offset + member.size;
                align = align.max(f.ty.align());
                member
            })
            .collect();
        Self {
            name,
            members,
            align,
            size: round_up(offset, align),
        }
    }
}

/// A Rust value that is one WGSL uniform field.
pub trait Wgsl {
    const TYPE: FieldType;
    /// Appends the value's bytes, little-endian, `TYPE.size()` of them.
    fn put(&self, out: &mut Vec<u8>);
}

/// A parameter struct shared with a WGSL module.
pub trait Uniform {
    /// The name of the WGSL struct.
    const STRUCT: &'static str;
    const FIELDS: &'static [Field];

    /// Writes each field in declaration order.
    fn put_fields(&self, out: &mut Writer);

    fn layout() -> Layout {
        Layout::of(Self::STRUCT, Self::FIELDS)
    }

    /// The bytes to upload to the uniform buffer, padded to a multiple of 16.
    fn to_bytes(&self) -> Vec<u8> {
        let layout = Self::layout();
        let mut out = Writer {
            bytes: Vec::with_capacity(layout.size as usize),
        };
        self.put_fields(&mut out);
        out.bytes.resize(round_up(layout.size, 16) as usize, 0);
        out.bytes
    }
}

/// Lays fields out one after another, padding each to its alignment.
pub struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    pub fn field<T: Wgsl>(&mut self, value: &T) {
        let offset = round_up(self.bytes.len() as u32, T::TYPE.align()) as usize;
        self.bytes.resize(offset, 0);
        value.put(&mut self.bytes);
    }
}

impl Wgsl for f32 {
    const TYPE: FieldType = FieldType::One(Ty::F32);
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl Wgsl for u32 {
    const TYPE: FieldType = FieldType::One(Ty::U32);
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl Wgsl for i32 {
    const TYPE: FieldType = FieldType::One(Ty::I32);
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

/// WGSL has no `bool` in host-shareable memory; it travels as a `u32` that is 0 or 1.
impl Wgsl for bool {
    const TYPE: FieldType = FieldType::One(Ty::U32);
    fn put(&self, out: &mut Vec<u8>) {
        u32::from(*self).put(out);
    }
}

macro_rules! vector {
    ($rust:ty, $ty:ident) => {
        impl Wgsl for $rust {
            const TYPE: FieldType = FieldType::One(Ty::$ty);
            fn put(&self, out: &mut Vec<u8>) {
                for v in self {
                    v.put(out);
                }
                // A vec3 is followed by the padding of its alignment, which the next field adds.
            }
        }
    };
}

vector!([f32; 2], Vec2F);
vector!([u32; 2], Vec2U);
vector!([i32; 2], Vec2I);
vector!([f32; 3], Vec3F);
vector!([f32; 4], Vec4F);
vector!([u32; 4], Vec4U);

impl<const N: usize> Wgsl for [[u32; 4]; N] {
    const TYPE: FieldType = FieldType::Array(Ty::Vec4U, N as u32);
    fn put(&self, out: &mut Vec<u8>) {
        for v in self {
            v.put(out);
        }
    }
}

/// A 64-bit seed for [`dither_base::hash`]. WGSL has no 64-bit integers, so it travels as a
/// `vec2<u32>` (low word first) and the shaders hash in pairs of 32-bit words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Seed(pub u64);

impl Wgsl for Seed {
    const TYPE: FieldType = FieldType::One(Ty::Vec2U);
    fn put(&self, out: &mut Vec<u8>) {
        [self.0 as u32, (self.0 >> 32) as u32].put(out);
    }
}

/// Declares a parameter struct and its [`Uniform`] description from one list of fields, so the
/// description always matches the struct.
#[macro_export]
macro_rules! uniform {
    (
        $(#[$meta:meta])*
        pub struct $name:ident as $wgsl:literal {
            $( $(#[$fmeta:meta])* pub $field:ident : $ty:ty, )*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: $ty, )*
        }

        impl $crate::uniform::Uniform for $name {
            const STRUCT: &'static str = $wgsl;
            const FIELDS: &'static [$crate::uniform::Field] = &[
                $( $crate::uniform::Field {
                    name: stringify!($field),
                    ty: <$ty as $crate::uniform::Wgsl>::TYPE,
                }, )*
            ];

            fn put_fields(&self, out: &mut $crate::uniform::Writer) {
                $( out.field(&self.$field); )*
            }
        }
    };
}

/// A choice that travels to WGSL as a `u32`. The shader declares a constant per variant named
/// `PREFIX_VARIANT`, which the tests check against [`Choice::index`].
pub trait Choice: Sized + Copy + 'static {
    /// The prefix of the WGSL constants.
    const PREFIX: &'static str;
    const ALL: &'static [Self];
    fn name(self) -> &'static str;
    fn index(self) -> u32;
    /// The variant's name in the WGSL constant, upper case.
    fn constant(self) -> String {
        format!(
            "{}_{}",
            Self::PREFIX,
            self.name().to_ascii_uppercase().replace('-', "_")
        )
    }
    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.name() == name)
    }
}

/// Declares an enum that implements [`Choice`] and [`Wgsl`]: variants numbered from 0 in order,
/// each with the name parameters use.
#[macro_export]
macro_rules! choice {
    (
        $(#[$meta:meta])*
        pub enum $name:ident as $prefix:literal {
            $( $(#[$vmeta:meta])* $variant:ident = $value:literal, )*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )*
        }

        impl $crate::uniform::Choice for $name {
            const PREFIX: &'static str = $prefix;
            const ALL: &'static [Self] = &[$( Self::$variant, )*];

            fn name(self) -> &'static str {
                match self {
                    $( Self::$variant => $value, )*
                }
            }

            fn index(self) -> u32 {
                self as u32
            }
        }

        impl $crate::uniform::Wgsl for $name {
            const TYPE: $crate::uniform::FieldType = $crate::uniform::FieldType::One($crate::uniform::Ty::U32);
            fn put(&self, out: &mut Vec<u8>) {
                (*self as u32).put(out);
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    crate::uniform! {
        /// A struct that needs every kind of padding.
        pub struct Mixed as "Mixed" {
            pub a: f32,
            pub b: [f32; 3],
            pub c: u32,
            pub d: [f32; 2],
            pub e: [[u32; 4]; 2],
            pub f: bool,
        }
    }

    #[test]
    fn layout_follows_the_wgsl_rules() {
        let layout = Mixed::layout();
        let offsets: Vec<(&str, u32, u32)> = layout.members.iter().map(|m| (m.name, m.offset, m.size)).collect();
        // vec3 aligns to 16 and a u32 fits in its tail; vec2 aligns to 8; arrays of vec4 to 16.
        assert_eq!(
            offsets,
            [
                ("a", 0, 4),
                ("b", 16, 12),
                ("c", 28, 4),
                ("d", 32, 8),
                ("e", 48, 32),
                ("f", 80, 4)
            ]
        );
        assert_eq!((layout.align, layout.size), (16, 96));
    }

    #[test]
    fn bytes_sit_at_their_offsets() {
        let value = Mixed {
            a: 1.0,
            b: [2.0, 3.0, 4.0],
            c: 5,
            d: [6.0, 7.0],
            e: [[8, 9, 10, 11], [12, 13, 14, 15]],
            f: true,
        };
        let bytes = value.to_bytes();
        assert_eq!(bytes.len(), 96);
        let word = |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(f32::from_bits(word(0)), 1.0);
        assert_eq!(f32::from_bits(word(24)), 4.0);
        assert_eq!(word(28), 5);
        assert_eq!(f32::from_bits(word(36)), 7.0);
        assert_eq!(word(48), 8);
        assert_eq!(word(76), 15);
        assert_eq!(word(80), 1);
    }

    #[test]
    fn seeds_split_low_word_first() {
        let mut out = Vec::new();
        Seed(0x0123_4567_89ab_cdef).put(&mut out);
        assert_eq!(out, [0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]);
    }
}
