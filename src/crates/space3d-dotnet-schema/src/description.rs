//! What C# says about the protocol of a game, in bytes (`dotnet/src/Space3d/Net/NetProtocol.cs` writes them):
//!
//! ```text
//! "S3NP" · u8 version · str game · layout input
//! · u8 n × (str name · u8 flags · layout)                  replicated structs; flag 1: only the owner gets it
//! · u8 n × (str name · u8 senders · u8 reliable · layout)  messages; senders: 1 client, 2 server, 3 both
//! · u8 n × (str name · u8 state)                           movement functions; state: a replicated struct or 255
//!
//! layout: u8 n × (str name · u8 kind · u8 flags · rest)    flag 1: never blended
//! rest:   u16 max for a text; u16 max · u8 item · [layout for a struct] for a list; nothing otherwise
//! str:    u8 length · UTF-8. Numbers are little-endian.
//! ```

use crate::layout::{Field, Kind, Layout};
use crate::slots::{MESSAGE_SLOTS, STATE_SLOTS};
use std::sync::Arc;

/// The first bytes, and the version of the format.
const START: &[u8] = b"S3NP\x01";

/// The most bytes of an input. It is sent with every tick, several times.
pub const MAX_INPUT_BYTES: usize = 64;
/// The most bytes of a replicated struct.
pub const MAX_STATE_BYTES: usize = 256;
/// The most bytes a message can have.
pub const MAX_MESSAGE_BYTES: usize = 4096;
/// The most movement functions.
pub const MAX_MOVEMENTS: usize = 8;

/// A replicated struct.
#[derive(Debug)]
pub struct State {
    /// The full name of the C# type.
    pub name: String,
    /// The name it is registered with: it carries the hash of the layout.
    pub registered: &'static str,
    pub layout: Arc<Layout>,
    /// Bytes of a value.
    pub size: usize,
    /// Only the owner of a thing gets it.
    pub owner_only: bool,
    /// A movement function changes it, so the owner's client predicts it.
    pub predicted: bool,
    pub(crate) hash: u64,
}

/// A message.
#[derive(Debug)]
pub struct Message {
    pub name: String,
    pub registered: &'static str,
    pub layout: Arc<Layout>,
    pub from_client: bool,
    pub from_server: bool,
    pub reliable: bool,
    /// The most bytes a value can have.
    pub max_bytes: usize,
}

/// A movement function.
#[derive(Debug)]
pub struct Movement {
    pub name: String,
    pub(crate) system: &'static str,
    /// The replicated struct it moves along with the pose, if any.
    pub state: Option<usize>,
}

/// The protocol of one game. Read once: the names it registers live as long as the program.
#[derive(Debug)]
pub struct Protocol {
    /// The game: a server only takes clients of the same.
    pub game: String,
    pub input: Arc<Layout>,
    /// Bytes of an input.
    pub input_size: usize,
    pub(crate) input_name: &'static str,
    pub states: Vec<State>,
    pub messages: Vec<Message>,
    pub movements: Vec<Movement>,
}

struct Reader<'a> {
    all: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let bytes = self
            .all
            .get(self.at..self.at + n)
            .ok_or("the description ends too early")?;
        self.at += n;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn str(&mut self) -> Result<String, String> {
        let n = usize::from(self.u8()?);
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| "a name is not UTF-8".to_owned())
    }

    fn name(&mut self) -> Result<String, String> {
        let name = self.str()?;
        if name.is_empty() {
            return Err("a name is empty".into());
        }
        Ok(name)
    }

    /// `depth` 0: a field; 1: the item of a list; 2: a field of a struct that is an item. A list holds no lists and
    /// no texts, and a struct in it only plain fields.
    fn kind(&mut self, code: u8, depth: u8) -> Result<Kind, String> {
        Ok(match code {
            1 => Kind::Bool,
            2 => Kind::I8,
            3 => Kind::U8,
            4 => Kind::I16,
            5 => Kind::U16,
            6 => Kind::I32,
            7 => Kind::U32,
            8 => Kind::I64,
            9 => Kind::U64,
            10 => Kind::F32,
            11 => Kind::F64,
            12 => Kind::Vec2,
            13 => Kind::Vec3,
            14 => Kind::Vec4,
            15 => Kind::Quat,
            16 if depth == 0 => Kind::Text(self.u16()?),
            17 if depth == 0 => {
                let max = self.u16()?;
                let item = self.u8()?;
                let item = self.kind(item, 1)?;
                Kind::List(max, Box::new(item))
            }
            18 if depth == 1 => Kind::Struct(self.layout(2)?),
            19 => Kind::Entity,
            other => return Err(format!("unknown kind of field {other}")),
        })
    }

    fn layout(&mut self, depth: u8) -> Result<Layout, String> {
        let n = self.u8()?;
        let mut fields = Vec::with_capacity(usize::from(n));
        for _ in 0..n {
            let name = self.name()?;
            let code = self.u8()?;
            let snap = self.u8()? & 1 != 0;
            let kind = self.kind(code, depth)?;
            fields.push(Field { name, kind, snap });
        }
        Ok(Layout { fields })
    }

    /// A layout whose values all have the same size, at most `most`.
    fn fixed(&mut self, what: &str, most: usize) -> Result<(Arc<Layout>, usize), String> {
        let layout = self.layout(0)?;
        let size = layout
            .size()
            .ok_or_else(|| format!("{what} cannot hold a text or a list"))?;
        if size > most {
            return Err(format!("{what} has {size} bytes, the limit is {most}"));
        }
        Ok((Arc::new(layout), size))
    }
}

/// FNV-1a, 64 bit.
fn hash(parts: &[&[u8]]) -> u64 {
    parts
        .iter()
        .flat_map(|part| part.iter())
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// A name that lives as long as the program, as the engine wants them.
fn leak(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn unique<'a>(names: impl Iterator<Item = &'a str>, what: &str) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(format!("there are two {what} named {name}"));
        }
    }
    Ok(())
}

impl Protocol {
    /// Read the description of a game.
    pub fn parse(bytes: &[u8]) -> Result<Arc<Self>, String> {
        let mut r = Reader { all: bytes, at: 0 };
        if r.take(START.len())? != START {
            return Err("this is not a protocol of this version: the C# library and the engine do not match".into());
        }
        let game = r.name()?;
        if game.len() > 32 {
            return Err(format!("the name of the game, {game}, is longer than 32 bytes"));
        }
        let input_start = r.at;
        let (input, input_size) = r.fixed("the input", MAX_INPUT_BYTES)?;
        let input_bytes = &bytes[input_start..r.at];

        let n = usize::from(r.u8()?);
        if n > STATE_SLOTS {
            return Err(format!("{n} replicated structs, the limit is {STATE_SLOTS}"));
        }
        let mut states = Vec::with_capacity(n);
        for _ in 0..n {
            let start = r.at;
            let name = r.name()?;
            let flags = r.u8()?;
            let (layout, size) = r.fixed(&name, MAX_STATE_BYTES)?;
            let hash = hash(&[&bytes[start..r.at]]);
            states.push(State {
                registered: leak(format!("cs.state.{name}#{hash:016x}")),
                name,
                layout,
                size,
                owner_only: flags & 1 != 0,
                predicted: false,
                hash,
            });
        }

        let n = usize::from(r.u8()?);
        if n > MESSAGE_SLOTS {
            return Err(format!("{n} messages, the limit is {MESSAGE_SLOTS}"));
        }
        let mut messages = Vec::with_capacity(n);
        for _ in 0..n {
            let start = r.at;
            let name = r.name()?;
            let senders = r.u8()?;
            let reliable = r.u8()? != 0;
            let layout = r.layout(0)?;
            let max_bytes = layout.max_size();
            if max_bytes > MAX_MESSAGE_BYTES {
                return Err(format!(
                    "a message {name} can have {max_bytes} bytes, the limit is {MAX_MESSAGE_BYTES}: lower its lengths"
                ));
            }
            if !(1..=3).contains(&senders) {
                return Err(format!("a message {name} has no sender"));
            }
            let hash = hash(&[&bytes[start..r.at]]);
            messages.push(Message {
                registered: leak(format!("cs.message.{name}#{hash:016x}")),
                name,
                layout: Arc::new(layout),
                from_client: senders & 1 != 0,
                from_server: senders & 2 != 0,
                reliable,
                max_bytes,
            });
        }

        let movements_start = r.at;
        let n = usize::from(r.u8()?);
        if n > MAX_MOVEMENTS {
            return Err(format!("{n} movement functions, the limit is {MAX_MOVEMENTS}"));
        }
        let mut movements = Vec::with_capacity(n);
        for _ in 0..n {
            let name = r.name()?;
            let state = match r.u8()? {
                255 => None,
                index => {
                    let state = states
                        .get_mut(usize::from(index))
                        .ok_or_else(|| format!("{name} moves a struct that is not replicated"))?;
                    if std::mem::replace(&mut state.predicted, true) {
                        return Err(format!("two movement functions move {}", state.name));
                    }
                    Some(usize::from(index))
                }
            };
            movements.push(Movement {
                system: leak(format!("cs.movement.{name}")),
                name,
                state,
            });
        }
        if movements.len() > 1 && movements.iter().any(|m| m.state.is_none()) {
            return Err("a movement function without a replicated struct has to be the only one".into());
        }
        if r.at != bytes.len() {
            return Err("there are bytes left over in the description".into());
        }
        unique(states.iter().map(|s| s.name.as_str()), "replicated structs")?;
        unique(messages.iter().map(|m| m.name.as_str()), "messages")?;
        unique(movements.iter().map(|m| m.name.as_str()), "movement functions")?;

        // The movement is part of what the input means, so another list of them is another protocol.
        let input_hash = hash(&[input_bytes, &bytes[movements_start..]]);
        Ok(Arc::new(Self {
            game,
            input,
            input_size,
            input_name: leak(format!("cs.input#{input_hash:016x}")),
            states,
            messages,
            movements,
        }))
    }
}
