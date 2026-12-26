#![warn(missing_docs)]
//! Author, parse and validate Space3d particle effects without initializing a renderer.
//! The particle runtime re-exports these types so tools and games share the same RON format.

pub mod curve;
pub mod effect;

pub use curve::*;
pub use effect::*;

/// Why an effect was rejected.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum EffectError {
    /// Malformed RON.
    #[error("RON: {0}")]
    Parse(String),
    /// A layer breaks a limit.
    #[error("layer {layer:?}: {reason}")]
    Invalid {
        /// Layer (or effect) name.
        layer: String,
        /// What is wrong.
        reason: String,
    },
    /// The handle is stale or was never issued.
    #[error("unknown effect handle")]
    UnknownHandle,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ron_validation_identifies_the_invalid_layer() {
        let src = r#"(layers: [(name: "trail", lifetime: 1.0), (name: "spark", lifetime: -1.0)])"#;
        assert!(matches!(
            ParticleEffect::from_ron(src),
            Err(EffectError::Invalid { layer, reason }) if layer == "spark" && reason.contains("lifetime")
        ));
    }
}
