//! Face ID for Control on the host: what this host allowed, sealed under a key only it derives,
//! and setup. Nothing here checks a device's change yet, and no device is refused anything by it.
pub(crate) mod store;

use crate::remote::{devices::Device, setup::Setups};
use anyhow::Result;
use std::collections::HashSet;
use workspace_core::{CONTROL_SETUP_LABEL, Command, pairing::KeyPair};

/// What Control's tags are for, and nothing else is.
const STORE_LABEL: &str = "wiffletree-control-store-v1";

/// How Face ID for Control runs, which a test replaces.
#[derive(Clone)]
pub struct Options {
    /// Off, nothing is set up or given.
    pub available: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            available: workspace_core::CONTROL_AVAILABLE,
        }
    }
}

pub(crate) struct Control {
    pub(crate) options: Options,
    pub(crate) setups: Setups,
    /// What the store holds that this host did not allow and has said so, by its content.
    pub(crate) not_allowed: HashSet<Vec<u8>>,
    /// How many more than are listed it last found.
    pub(crate) not_allowed_more: usize,
}
impl Control {
    pub(crate) fn new(options: Options) -> Self {
        Self {
            options,
            setups: Setups::new(CONTROL_SETUP_LABEL),
            not_allowed: HashSet::new(),
            not_allowed_more: 0,
        }
    }
    /// Refuses what this build does not do: giving, where releases do not, and the switch and the
    /// check, which no build has yet.
    pub(crate) fn refuse_if_unavailable(&self, command: &Command) -> Result<()> {
        let not_built = matches!(
            command,
            Command::ControlSetRequired { .. }
                | Command::ControlNonce
                | Command::ControlCheck { .. }
                | Command::ControlResume { .. }
                | Command::ControlRecover { .. }
                | Command::ControlForget
        );
        anyhow::ensure!(
            !not_built && (self.options.available || !command.sets_control_up()),
            workspace_core::CONTROL_UNAVAILABLE
        );
        Ok(())
    }
}

/// What the host tags a device's Control key with.
pub(crate) fn key_tag(host: &KeyPair, device: &Device, key: &[u8]) -> Vec<u8> {
    let fields = [b"key", device.id.as_bytes(), &device.public_key, key];
    host.tag(STORE_LABEL, &fields)
}

/// What it tags a device's exemption with.
pub(crate) fn exemption_tag(host: &KeyPair, device: &Device) -> Vec<u8> {
    let fields = [b"exempt", device.id.as_bytes(), &device.public_key];
    host.tag(STORE_LABEL, &fields)
}

/// What stands for a recovery code in the store.
pub(crate) fn code_tag(host: &KeyPair, device: &Device, key: &[u8], code: &[u8]) -> Vec<u8> {
    let fields = [b"code", device.id.as_bytes(), &device.public_key, key, code];
    host.tag(STORE_LABEL, &fields)
}

/// What it tags the switch's row with.
pub(crate) fn switch_tag(host: &KeyPair, state: &str, number: u64, change: &[u8]) -> Vec<u8> {
    let number = number.to_be_bytes();
    let fields = [b"switch", state.as_bytes(), &number, change];
    host.tag(STORE_LABEL, &fields)
}
