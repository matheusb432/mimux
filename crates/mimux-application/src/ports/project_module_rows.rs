use mimux_models::ProjectId;

/// The rows the server's modules, such as tasks and git, keep for a core project by its ID, outside
/// core's foreign keys. Methods execute within the supplied transaction and never control its
/// lifecycle.
#[allow(async_fn_in_trait)]
pub trait ProjectModuleRows<T>: Send + Sync + 'static {
    /// Drops the module rows this port covers for `id`, reporting whether any were there.
    async fn delete(&self, id: &ProjectId, tx: &mut T) -> anyhow::Result<bool>;
}
