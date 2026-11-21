/// The most tasks one pwf session takes. Its agent links those tasks through `PWF_SESSION`, so
/// the tasks module's sessions and mimux's agents share this bound; it lives here because the
/// architecture gate lets both modules' models reach the replica module's models and nothing
/// else outside their own module.
pub const SESSION_TASKS_MAX: usize = 8;
