//! Schema registration, freezing, queries and component masks.

use super::{
    Audience, ComponentEntry, ComponentInfo, ComponentKind, ComponentRule, FNV_OFFSET, InputEntry, MAX_COMPONENTS,
    MessageConfig, MessageEntry, ReplicationRegistry, TypedComponent, TypedInput, TypedMessage, fnv1a,
};
use crate::input::NetInput;
use crate::messages::NetMessage;
use space3d_core::hecs::Component;
use std::any::TypeId;

fn audience_schema(audience: Audience) -> &'static str {
    match audience {
        Audience::All => "all",
        Audience::Owner => "owner",
        Audience::ExceptOwner => "except_owner",
        Audience::Team => "team",
        Audience::Custom(_) => "custom",
    }
}

impl ReplicationRegistry {
    fn assert_open(&self, what: &str, name: &str) {
        assert!(
            !self.frozen,
            "ReplicationRegistry: cannot register {what} {name:?} after the registry froze (first Startup)"
        );
    }

    /// Register a component. Panics if frozen, if `name` or `T` is already registered, or
    /// beyond [`MAX_COMPONENTS`].
    pub fn register_component<T: Component + Clone>(
        &mut self,
        name: &'static str,
        rule: ComponentRule<T>,
    ) -> &mut Self {
        self.assert_open("component", name);
        assert!(
            !self.components.iter().any(|c| c.name == name),
            "ReplicationRegistry: component name {name:?} registered twice"
        );
        assert!(
            !self.components.iter().any(|c| c.type_id == TypeId::of::<T>()),
            "ReplicationRegistry: component type {} registered twice",
            std::any::type_name::<T>()
        );
        assert!(
            self.components.len() < MAX_COMPONENTS,
            "ReplicationRegistry: at most {MAX_COMPONENTS} replicated components"
        );
        assert!(
            !rule.mode.is_interpolated() || rule.interpolate.is_some(),
            "ReplicationRegistry: {name:?} is interpolated without an interpolation function"
        );
        self.components.push(ComponentEntry {
            name,
            type_id: TypeId::of::<T>(),
            kind: None,
            mode: rule.mode,
            audience: rule.audience,
            send: rule.send,
            priority: rule.priority,
            quantize_authoritative: rule.quantize_authoritative,
            schema_id: rule.codec.schema_id(),
            ops: Box::new(TypedComponent { rule }),
        });
        self
    }

    /// Register the input type (exactly one per game). Panics if frozen or already set.
    pub fn register_input<I: NetInput>(&mut self, name: &'static str) -> &mut Self {
        self.assert_open("input", name);
        assert!(
            self.input.is_none(),
            "ReplicationRegistry: the input type is already registered as {:?}",
            self.input_name()
        );
        self.input = Some(InputEntry {
            name,
            type_id: TypeId::of::<I>(),
            ops: Box::new(TypedInput::<I>(std::marker::PhantomData)),
        });
        self
    }

    /// Register a message type. Panics if frozen or duplicated.
    pub fn register_message<M: NetMessage>(&mut self, name: &'static str, config: MessageConfig) -> &mut Self {
        self.assert_open("message", name);
        assert!(
            !self
                .messages
                .iter()
                .any(|m| m.name == name || m.type_id == TypeId::of::<M>()),
            "ReplicationRegistry: message {name:?} ({}) registered twice",
            std::any::type_name::<M>()
        );
        assert!(self.messages.len() < usize::from(u16::MAX), "too many message types");
        self.messages.push(MessageEntry {
            name,
            type_id: TypeId::of::<M>(),
            config,
            kind: 0,
            ops: Box::new(TypedMessage::<M>(std::marker::PhantomData)),
        });
        self
    }

    /// Assign kinds by sorted name and compute the schema hash (FNV-1a 64 over
    /// `PROTOCOL_VERSION`, each component `name|schema_id|mode|audience`, the input name and
    /// each message `name|lane|direction`). Idempotent. Called by the replication plugins at
    /// the first `Startup`.
    pub fn freeze(&mut self) {
        if self.frozen {
            return;
        }
        self.components.sort_by(|a, b| a.name.cmp(b.name));
        for (i, c) in self.components.iter_mut().enumerate() {
            c.kind = Some(ComponentKind(i as u16));
        }
        self.messages.sort_by(|a, b| a.name.cmp(b.name));
        for (i, m) in self.messages.iter_mut().enumerate() {
            m.kind = i as u16;
        }
        self.frozen = true;
        let mut h = fnv1a(FNV_OFFSET, &crate::protocol::PROTOCOL_VERSION.to_le_bytes());
        for line in self.schema_lines() {
            h = fnv1a(h, line.as_bytes());
            h = fnv1a(h, b"\n");
        }
        self.schema_hash = h;
    }

    fn schema_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in &self.components {
            out.push(format!(
                "component|{}|{}|{:?}|{}",
                c.name,
                c.schema_id,
                c.mode,
                audience_schema(c.audience)
            ));
        }
        out.push(format!("input|{}", self.input_name().unwrap_or("")));
        for m in &self.messages {
            out.push(format!(
                "message|{}|{:?}|{:?}",
                m.name, m.config.lane, m.config.direction
            ));
        }
        out
    }

    /// Whether [`Self::freeze`] ran.
    pub fn is_frozen(&self) -> bool {
        self.frozen
    }

    /// Schema hash carried in `Hello`. Panics if not frozen.
    pub fn schema_hash(&self) -> u64 {
        assert!(self.frozen, "ReplicationRegistry::schema_hash before freeze");
        self.schema_hash
    }

    /// Human-readable schema lines (admin `GET /admin/v1/schema`, mismatch debugging).
    pub fn manifest(&self) -> Vec<String> {
        let mut out = vec![format!("protocol|{}", crate::protocol::PROTOCOL_VERSION)];
        out.extend(self.schema_lines());
        if self.frozen {
            out.push(format!("schema_hash|{:016x}", self.schema_hash));
        } else {
            out.push("schema_hash|<not frozen>".into());
        }
        out
    }

    /// Number of registered components.
    pub fn component_count(&self) -> usize {
        self.components.len()
    }

    /// Kind of component type `T` (after freeze).
    pub fn kind_of<T: 'static>(&self) -> Option<ComponentKind> {
        self.components
            .iter()
            .find(|c| c.type_id == TypeId::of::<T>())
            .and_then(|c| c.kind)
    }

    /// Kind by registered name (after freeze).
    pub fn kind_by_name(&self, name: &str) -> Option<ComponentKind> {
        self.components.iter().find(|c| c.name == name).and_then(|c| c.kind)
    }

    /// Description of a registered component.
    pub fn component_info(&self, kind: ComponentKind) -> Option<ComponentInfo> {
        let c = self.components.get(usize::from(kind.0))?;
        Some(ComponentInfo {
            name: c.name,
            kind: c.kind?,
            mode: c.mode,
            audience: c.audience,
            send: c.send,
            priority: c.priority,
            schema_id: c.schema_id.clone(),
        })
    }

    /// Registered input name, if any.
    pub fn input_name(&self) -> Option<&'static str> {
        self.input.as_ref().map(|i| i.name)
    }

    /// Whether `I` is the registered input type (an `InputSampler<J>` for any other `J` is
    /// never called).
    pub fn input_is<I: 'static>(&self) -> bool {
        self.input.as_ref().is_some_and(|i| i.type_id == TypeId::of::<I>())
    }

    /// Registered message names in kind order (after freeze).
    pub fn message_names(&self) -> Vec<&'static str> {
        self.messages.iter().map(|m| m.name).collect()
    }

    /// Kind + config of message type `M` (after freeze).
    pub fn message_kind<M: 'static>(&self) -> Option<(u16, MessageConfig)> {
        if !self.frozen {
            return None;
        }
        self.messages
            .iter()
            .find(|m| m.type_id == TypeId::of::<M>())
            .map(|m| (m.kind, m.config))
    }

    pub(crate) fn components(&self) -> &[ComponentEntry] {
        &self.components
    }

    pub(crate) fn component(&self, kind: u16) -> Option<&ComponentEntry> {
        self.components.get(usize::from(kind))
    }

    pub(crate) fn input(&self) -> Option<&InputEntry> {
        self.input.as_ref()
    }

    pub(crate) fn message(&self, kind: u16) -> Option<&MessageEntry> {
        self.messages.get(usize::from(kind))
    }

    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    pub(crate) fn message_by_type(&self, type_id: TypeId) -> Option<&MessageEntry> {
        self.messages.iter().find(|m| m.type_id == type_id)
    }

    /// Mask of all registered kinds with a predicted client mode.
    pub(crate) fn predicted_mask(&self) -> u64 {
        self.components
            .iter()
            .filter(|c| c.mode.is_predicted())
            .fold(0, |m, c| m | c.bit())
    }

    /// Mask of all kinds interpolated on non-predicting clients.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn interpolated_mask(&self) -> u64 {
        self.components
            .iter()
            .filter(|c| c.mode.is_interpolated())
            .fold(0, |m, c| m | c.bit())
    }

    /// Mask of all kinds with authoritative quantization.
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    pub(crate) fn quantized_mask(&self) -> u64 {
        self.components
            .iter()
            .filter(|c| c.quantize_authoritative)
            .fold(0, |m, c| m | c.bit())
    }
}
