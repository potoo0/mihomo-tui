use super::ListTab;

impl ListTab<String> {
    pub(in super::super) fn rules() -> Self {
        Self::new(
            |metadata| &metadata.rules,
            |metadata| &mut metadata.rules,
            "overrides.editor.rule_add_template",
            "overrides.editor.rule_delete_template",
        )
    }
}
