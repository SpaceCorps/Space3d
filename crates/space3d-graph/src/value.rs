//! [`Value`]s carried on data pins and the [`PinType`]s that type them.

use serde::{Deserialize, Serialize};
use space3d_core::Entity;
use space3d_core::glam::Vec3;
use std::fmt;

/// Type of a pin. `Exec` pins carry control flow; every other type carries a [`Value`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PinType {
    /// Execution flow (white arrow pins).
    Exec,
    /// `true` / `false`.
    Bool,
    /// 64-bit integer.
    Int,
    /// 64-bit float.
    Float,
    /// 3D vector.
    Vec3,
    /// Text.
    String,
    /// An entity (or nothing).
    Entity,
    /// Anything (comparison, variables, event payloads).
    Any,
}

impl PinType {
    /// Can an output of type `from` be wired into an input of type `self`?
    ///
    /// Same type, `Any` on either side, and `Int` → `Float` (widening). `Exec` connects only
    /// to `Exec`.
    pub fn accepts(self, from: PinType) -> bool {
        use PinType::*;
        match (self, from) {
            (Exec, Exec) => true,
            (Exec, _) | (_, Exec) => false,
            (Any, _) | (_, Any) => true,
            (Float, Int) => true,
            (a, b) => a == b,
        }
    }

    /// The value an unconnected input of this type starts with.
    pub fn default_value(self) -> Value {
        match self {
            PinType::Exec | PinType::Any => Value::None,
            PinType::Bool => Value::Bool(false),
            PinType::Int => Value::Int(0),
            PinType::Float => Value::Float(0.0),
            PinType::Vec3 => Value::Vec3([0.0; 3]),
            PinType::String => Value::String(String::new()),
            PinType::Entity => Value::SelfEntity,
        }
    }

    /// Short name ("float", "vec3", ...).
    pub fn label(self) -> &'static str {
        match self {
            PinType::Exec => "exec",
            PinType::Bool => "bool",
            PinType::Int => "int",
            PinType::Float => "float",
            PinType::Vec3 => "vec3",
            PinType::String => "string",
            PinType::Entity => "entity",
            PinType::Any => "any",
        }
    }
}

/// A value on a data pin, in a variable or an event payload.
///
/// Serialized as RON enums: `Float(1.5)`, `Vec3((0.0, 1.0, 0.0))`, `String("door")`.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub enum Value {
    /// Nothing (unset, "no entity").
    #[default]
    None,
    /// Boolean.
    Bool(bool),
    /// Integer.
    Int(i64),
    /// Float.
    Float(f64),
    /// Vector `(x, y, z)`.
    Vec3([f32; 3]),
    /// Text.
    String(String),
    /// The entity the graph runs on (default of an unconnected entity input).
    SelfEntity,
    /// A live entity (`Entity::to_bits`); meaningless in a saved file.
    Entity(u64),
}

impl Value {
    /// The runtime type of this value (`None` → `Any`).
    pub fn pin_type(&self) -> PinType {
        match self {
            Value::None => PinType::Any,
            Value::Bool(_) => PinType::Bool,
            Value::Int(_) => PinType::Int,
            Value::Float(_) => PinType::Float,
            Value::Vec3(_) => PinType::Vec3,
            Value::String(_) => PinType::String,
            Value::SelfEntity | Value::Entity(_) => PinType::Entity,
        }
    }

    /// Truthiness: `false`, `0`, `0.0`, `""` and `None` are false.
    pub fn as_bool(&self) -> bool {
        match self {
            Value::None => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Vec3(v) => v.iter().any(|c| *c != 0.0),
            Value::String(s) => !s.is_empty(),
            Value::SelfEntity | Value::Entity(_) => true,
        }
    }

    /// Numeric value (`Int` widens, `Bool` is 0/1, anything else 0).
    pub fn as_f64(&self) -> f64 {
        match self {
            Value::Int(i) => *i as f64,
            Value::Float(f) => *f,
            Value::Bool(b) => f64::from(u8::from(*b)),
            _ => 0.0,
        }
    }

    /// Integer value (`Float` truncates toward zero).
    pub fn as_i64(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            Value::Float(f) => *f as i64,
            Value::Bool(b) => i64::from(*b),
            _ => 0,
        }
    }

    /// Vector value (a number `n` becomes `(n, n, n)`).
    pub fn as_vec3(&self) -> Vec3 {
        match self {
            Value::Vec3(v) => Vec3::from_array(*v),
            Value::Int(_) | Value::Float(_) => Vec3::splat(self.as_f64() as f32),
            _ => Vec3::ZERO,
        }
    }

    /// Text value (other values are formatted).
    pub fn as_string(&self) -> String {
        match self {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }

    /// Entity value, resolving [`Value::SelfEntity`] to `me`.
    pub fn as_entity(&self, me: Entity) -> Option<Entity> {
        match self {
            Value::SelfEntity => Some(me),
            Value::Entity(bits) => Entity::from_bits(*bits),
            _ => None,
        }
    }

    /// Wrap an entity.
    pub fn entity(e: Entity) -> Self {
        Value::Entity(e.to_bits().get())
    }

    /// Wrap a vector.
    pub fn vec3(v: Vec3) -> Self {
        Value::Vec3(v.to_array())
    }

    /// Convert to the type of a pin (numbers widen/truncate; `Any` keeps the value).
    pub fn coerce(self, ty: PinType) -> Value {
        match (ty, &self) {
            (PinType::Float, Value::Int(_) | Value::Bool(_)) => Value::Float(self.as_f64()),
            (PinType::Int, Value::Float(_) | Value::Bool(_)) => Value::Int(self.as_i64()),
            (PinType::Bool, v) if !matches!(v, Value::Bool(_)) => Value::Bool(v.as_bool()),
            (PinType::Vec3, Value::Int(_) | Value::Float(_)) => Value::vec3(self.as_vec3()),
            (PinType::String, v) if !matches!(v, Value::String(_)) => Value::String(v.as_string()),
            _ => self,
        }
    }

    /// Loose equality used by the `Equal` node: numbers compare by value across `Int`/`Float`.
    pub fn loose_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => self.as_f64() == other.as_f64(),
            (a, b) => a == b,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::None => f.write_str("none"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(x) => write!(f, "{x:.3}"),
            Value::Vec3([x, y, z]) => write!(f, "({x:.2}, {y:.2}, {z:.2})"),
            Value::String(s) => write!(f, "\"{s}\""),
            Value::SelfEntity => f.write_str("self"),
            Value::Entity(bits) => match Entity::from_bits(*bits) {
                Some(e) => write!(f, "entity {}v{}", e.id(), e.generation()),
                None => f.write_str("entity ?"),
            },
        }
    }
}

/// Rust types usable as pin types in [`crate::graph_node!`] and
/// [`crate::NodeRegistry::register_event`].
pub trait GraphType: Sized {
    /// The pin type.
    const PIN: PinType;
    /// Read from a value (`me` resolves [`Value::SelfEntity`]).
    fn from_value(v: &Value, me: Entity) -> Self;
    /// Write as a value.
    fn into_value(self) -> Value;
}

impl GraphType for bool {
    const PIN: PinType = PinType::Bool;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.as_bool()
    }
    fn into_value(self) -> Value {
        Value::Bool(self)
    }
}
impl GraphType for i64 {
    const PIN: PinType = PinType::Int;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.as_i64()
    }
    fn into_value(self) -> Value {
        Value::Int(self)
    }
}
impl GraphType for i32 {
    const PIN: PinType = PinType::Int;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.as_i64() as i32
    }
    fn into_value(self) -> Value {
        Value::Int(self.into())
    }
}
impl GraphType for f64 {
    const PIN: PinType = PinType::Float;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.as_f64()
    }
    fn into_value(self) -> Value {
        Value::Float(self)
    }
}
impl GraphType for f32 {
    const PIN: PinType = PinType::Float;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.as_f64() as f32
    }
    fn into_value(self) -> Value {
        Value::Float(self.into())
    }
}
impl GraphType for Vec3 {
    const PIN: PinType = PinType::Vec3;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.as_vec3()
    }
    fn into_value(self) -> Value {
        Value::vec3(self)
    }
}
impl GraphType for String {
    const PIN: PinType = PinType::String;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.as_string()
    }
    fn into_value(self) -> Value {
        Value::String(self)
    }
}
impl GraphType for Option<Entity> {
    const PIN: PinType = PinType::Entity;
    fn from_value(v: &Value, me: Entity) -> Self {
        v.as_entity(me)
    }
    fn into_value(self) -> Value {
        self.map_or(Value::None, Value::entity)
    }
}
impl GraphType for Value {
    const PIN: PinType = PinType::Any;
    fn from_value(v: &Value, _: Entity) -> Self {
        v.clone()
    }
    fn into_value(self) -> Value {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_compatibility() {
        assert!(PinType::Float.accepts(PinType::Int));
        assert!(!PinType::Int.accepts(PinType::Float));
        assert!(PinType::Any.accepts(PinType::Vec3));
        assert!(PinType::Vec3.accepts(PinType::Any));
        assert!(!PinType::Exec.accepts(PinType::Any));
        assert!(!PinType::Bool.accepts(PinType::Exec));
    }

    #[test]
    fn coercion_and_equality() {
        assert_eq!(Value::Int(3).coerce(PinType::Float), Value::Float(3.0));
        assert_eq!(Value::Float(2.9).coerce(PinType::Int), Value::Int(2));
        assert!(Value::Int(2).loose_eq(&Value::Float(2.0)));
        assert_eq!(Value::Float(1.0).as_vec3(), Vec3::ONE);
    }
}
