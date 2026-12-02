//! Plugins in the window (filled in below).

use super::*;

impl GuiApp {
    /// (plugin, command id, title) of every command the running plugins offer.
    pub(super) fn plugin_commands(&self) -> Vec<(String, String, String)> {
        Vec::new()
    }

    pub(super) fn run_plugin_command(&mut self, _plugin: &str, _command: &str) {}
}
