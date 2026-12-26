//! The fields of a struct of the game, as bytes: how they are checked, blended and compared.
//!
//! A value is its fields one after another, without gaps, little-endian. C# and the engine agree on that and never
//! on how .NET keeps a struct in memory.

use space3d_core::glam::Quat;

/// The kind of one field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 1 byte, 0 or 1.
    Bool,
    /// Whole numbers; also enums.
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    /// Numbers with a point.
    F32,
    F64,
    /// 2, 3 and 4 floats.
    Vec2,
    Vec3,
    Vec4,
    /// A rotation: 4 floats, x y z w.
    Quat,
    /// A networked thing: 8 bytes, 0 for none. Which number stands for it differs from side to side.
    Entity,
    /// Text of at most so many UTF-16 units: a `u16` with its length in bytes, then UTF-8. Messages only.
    Text(u16),
    /// At most so many items of one kind: a `u16` with their number, then each. Messages only.
    List(u16, Box<Kind>),
    /// Several plain fields, as the item of a list.
    Struct(Layout),
}

/// One field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    /// Never blended between two states: it changes at once.
    pub snap: bool,
}

/// The fields of one struct, in the order of their bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub fields: Vec<Field>,
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], &'static str> {
    let (head, tail) = rest.split_at_checked(n).ok_or("it ends too early")?;
    *rest = tail;
    Ok(head)
}

fn take_u16(rest: &mut &[u8]) -> Result<u16, &'static str> {
    take(rest, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn f32_of(bytes: &[u8]) -> f32 {
    f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn f64_of(bytes: &[u8]) -> f64 {
    let mut b = [0; 8];
    b.copy_from_slice(bytes);
    f64::from_le_bytes(b)
}

/// Equal but for the last bits: the same sum gives not quite the same number on every processor.
fn close(x: f64, y: f64) -> bool {
    x == y || (x.is_nan() && y.is_nan()) || (x - y).abs() <= 1e-3 + 1e-6 * x.abs().max(y.abs())
}

impl Kind {
    /// Bytes of a value, for a kind where each has as many.
    pub fn size(&self) -> Option<usize> {
        Some(match self {
            Self::Bool | Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 | Self::Vec2 | Self::Entity => 8,
            Self::Vec3 => 12,
            Self::Vec4 | Self::Quat => 16,
            Self::Struct(layout) => layout.size()?,
            Self::Text(_) | Self::List(..) => return None,
        })
    }

    /// The most bytes a value can have.
    pub fn max_size(&self) -> usize {
        match self {
            Self::Text(max) => 2 + 3 * usize::from(*max),
            Self::List(max, item) => 2 + usize::from(*max) * item.max_size(),
            Self::Struct(layout) => layout.max_size(),
            _ => self.size().unwrap_or(0),
        }
    }

    fn check(&self, rest: &mut &[u8]) -> Result<(), &'static str> {
        match self {
            Self::Bool => {
                if take(rest, 1)?[0] > 1 {
                    return Err("a bool is neither 0 nor 1");
                }
            }
            Self::F32 | Self::Vec2 | Self::Vec3 | Self::Vec4 | Self::Quat => {
                let size = self.size().unwrap_or(0);
                if !take(rest, size)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|c| f32_of(c).is_finite())
                {
                    return Err("a number is not finite");
                }
            }
            Self::F64 => {
                if !f64_of(take(rest, 8)?).is_finite() {
                    return Err("a number is not finite");
                }
            }
            Self::Text(max) => {
                let n = usize::from(take_u16(rest)?);
                let text = std::str::from_utf8(take(rest, n)?).map_err(|_| "a text is not UTF-8")?;
                if text.encode_utf16().count() > usize::from(*max) {
                    return Err("a text is too long");
                }
            }
            Self::List(max, item) => {
                let n = take_u16(rest)?;
                if n > *max {
                    return Err("a list is too long");
                }
                for _ in 0..n {
                    item.check(rest)?;
                }
            }
            Self::Struct(layout) => layout.check_fields(rest)?,
            _ => {
                take(rest, self.size().unwrap_or(0))?;
            }
        }
        Ok(())
    }

    fn map_entities(&self, bytes: &mut [u8], at: &mut usize, map: &mut dyn FnMut(u64) -> u64) {
        let length = |bytes: &[u8], at: usize| {
            bytes
                .get(at..at + 2)
                .map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])))
        };
        match self {
            Self::Entity => {
                if let Some(value) = bytes.get_mut(*at..*at + 8) {
                    let mut old = [0; 8];
                    old.copy_from_slice(value);
                    value.copy_from_slice(&map(u64::from_le_bytes(old)).to_le_bytes());
                }
                *at += 8;
            }
            Self::Text(_) => *at += 2 + length(bytes, *at),
            Self::List(_, item) => {
                let n = length(bytes, *at);
                *at += 2;
                for _ in 0..n {
                    item.map_entities(bytes, at, map);
                }
            }
            Self::Struct(layout) => {
                for field in &layout.fields {
                    field.kind.map_entities(bytes, at, map);
                }
            }
            _ => *at += self.size().unwrap_or(0),
        }
    }
}

impl Layout {
    /// Bytes of every value, if each has as many.
    pub fn size(&self) -> Option<usize> {
        self.fields.iter().map(|f| f.kind.size()).sum()
    }

    /// The most bytes a value can have.
    pub fn max_size(&self) -> usize {
        self.fields.iter().map(|f| f.kind.max_size()).sum()
    }

    /// Whether `bytes` are one value of this layout and nothing else, with texts and lists within their limits and
    /// finite numbers. For what a client sent, before C# sees it.
    pub fn check(&self, bytes: &[u8]) -> Result<(), &'static str> {
        let mut rest = bytes;
        self.check_fields(&mut rest)?;
        if rest.is_empty() {
            Ok(())
        } else {
            Err("there are bytes left over")
        }
    }

    fn check_fields(&self, rest: &mut &[u8]) -> Result<(), &'static str> {
        self.fields.iter().try_for_each(|f| f.kind.check(rest))
    }

    /// Change every thing that a value refers to.
    pub fn map_entities(&self, bytes: &mut [u8], mut map: impl FnMut(u64) -> u64) {
        let mut at = 0;
        for field in &self.fields {
            field.kind.map_entities(bytes, &mut at, &mut map);
        }
    }

    /// Each field of a layout of one size with the place of its bytes. A value of another length ends early.
    pub(crate) fn places(&self, length: usize) -> impl Iterator<Item = (std::ops::Range<usize>, &Field)> {
        self.fields.iter().scan(0, move |at, field| {
            let range = *at..*at + field.kind.size()?;
            *at = range.end;
            (range.end <= length).then_some((range, field))
        })
    }

    /// Make a value of one size safe to use: bools are 0 or 1 and numbers are finite.
    pub fn sanitize(&self, bytes: &mut [u8]) {
        for (at, field) in self.places(bytes.len()) {
            let value = &mut bytes[at];
            match field.kind {
                Kind::Bool => value[0] = u8::from(value[0] != 0),
                Kind::F32 | Kind::Vec2 | Kind::Vec3 | Kind::Vec4 | Kind::Quat => {
                    for c in value.as_chunks_mut::<4>().0 {
                        if !f32_of(c).is_finite() {
                            c.fill(0);
                        }
                    }
                }
                Kind::F64 if !f64_of(value).is_finite() => value.fill(0),
                _ => {}
            }
        }
    }

    /// The value a fraction `t` of the way from `a` to `b`: numbers with a point move along, rotations turn, and
    /// everything else (and a field marked so) is that of `a` until `t` is 1.
    pub(crate) fn blend(&self, a: &[u8], b: &[u8], t: f32) -> Vec<u8> {
        let mut out = a.to_vec();
        if a.len() != b.len() {
            return out;
        }
        for (at, field) in self.places(a.len()) {
            let (x, y) = (&a[at.clone()], &b[at.clone()]);
            let to = &mut out[at];
            match field.kind {
                Kind::F32 | Kind::Vec2 | Kind::Vec3 | Kind::Vec4 if !field.snap => lerp(x, y, t, to),
                Kind::F64 if !field.snap => {
                    let (x, y) = (f64_of(x), f64_of(y));
                    to.copy_from_slice(&(x + (y - x) * f64::from(t)).to_le_bytes());
                }
                Kind::Quat if !field.snap => {
                    let quat =
                        |v: &[u8]| Quat::from_xyzw(f32_of(&v[0..]), f32_of(&v[4..]), f32_of(&v[8..]), f32_of(&v[12..]));
                    let (p, q) = (quat(x), quat(y));
                    // A `default(Quaternion)` is no rotation at all, and cannot be turned from.
                    if p.is_normalized() && q.is_normalized() {
                        let turned = p.slerp(q, t).to_array();
                        for (c, v) in to.as_chunks_mut::<4>().0.iter_mut().zip(turned) {
                            *c = v.to_le_bytes();
                        }
                    } else {
                        lerp(x, y, t, to);
                    }
                }
                _ if t >= 1.0 => to.copy_from_slice(y),
                _ => {}
            }
        }
        out
    }

    /// Whether two values of one size differ by more than rounding does.
    pub(crate) fn differ(&self, a: &[u8], b: &[u8]) -> bool {
        a.len() != b.len()
            || self.places(a.len()).any(|(at, field)| {
                let (x, y) = (&a[at.clone()], &b[at]);
                match field.kind {
                    Kind::F32 | Kind::Vec2 | Kind::Vec3 | Kind::Vec4 | Kind::Quat => x
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(y.as_chunks::<4>().0)
                        .any(|(x, y)| !close(f32_of(x).into(), f32_of(y).into())),
                    Kind::F64 => !close(f64_of(x), f64_of(y)),
                    _ => x != y,
                }
            })
    }
}

fn lerp(x: &[u8], y: &[u8], t: f32, to: &mut [u8]) {
    let (x, y) = (x.as_chunks::<4>().0, y.as_chunks::<4>().0);
    for ((x, y), c) in x.iter().zip(y).zip(to.as_chunks_mut::<4>().0) {
        let (x, y) = (f32_of(x), f32_of(y));
        *c = (x + (y - x) * t).to_le_bytes();
    }
}
