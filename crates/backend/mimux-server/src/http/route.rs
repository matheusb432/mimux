pub(crate) struct ApiRoute {
    path: &'static str,
    operation_id: &'static str,
    tag: &'static str,
}

impl ApiRoute {
    pub(crate) const fn new(
        path: &'static str,
        operation_id: &'static str,
        tag: &'static str,
    ) -> Self {
        assert!(!path.is_empty(), "API route path must not be empty");
        assert!(
            path.as_bytes()[0] == b'/',
            "API route path must be absolute"
        );
        assert!(
            !operation_id.is_empty(),
            "API operation id must not be empty"
        );
        assert!(!tag.is_empty(), "API route tag must not be empty");
        Self {
            path,
            operation_id,
            tag,
        }
    }

    pub(crate) const fn path(&self) -> &'static str {
        self.path
    }

    pub(crate) const fn operation_id(&self) -> &'static str {
        self.operation_id
    }

    pub(crate) const fn tag(&self) -> &'static str {
        self.tag
    }
}
