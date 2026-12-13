use yaml_serde::Mapping;

use super::ListTab;

impl ListTab<Mapping> {
    pub(in super::super) fn proxies() -> Self {
        Self::new(
            |metadata| &metadata.proxies,
            |metadata| &mut metadata.proxies,
            "overrides.editor.proxy_add_template",
            "overrides.editor.proxy_delete_template",
        )
    }
}
