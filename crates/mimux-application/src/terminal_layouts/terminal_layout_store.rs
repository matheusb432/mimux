use mimux_models::terminal_layout::TerminalLayoutId;

use crate::terminal_layouts::TerminalLayoutError;

#[allow(async_fn_in_trait)]
pub trait TerminalLayoutStore<T>: Send + Sync {
    async fn is_default(&self, id: TerminalLayoutId, tx: &mut T) -> anyhow::Result<bool>;
    async fn delete(&self, id: TerminalLayoutId, tx: &mut T) -> Result<bool, TerminalLayoutError>;
}
