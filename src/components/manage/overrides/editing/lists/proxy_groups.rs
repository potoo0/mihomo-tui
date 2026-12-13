use yaml_serde::Mapping;

use super::ListTab;

impl ListTab<Mapping> {
    pub(in super::super) fn proxy_groups() -> Self {
        Self::new(
            |metadata| &metadata.proxy_groups,
            |metadata| &mut metadata.proxy_groups,
            "overrides.editor.group_add_template",
            "overrides.editor.group_delete_template",
        )
    }
}
