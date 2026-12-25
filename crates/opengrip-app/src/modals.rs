/// Native dialog window kinds managed by [`ModalStack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NativeDialogKind {
    Connect,
    About,
    Settings,
    HistoryDetail,
    Params,
    Export,
    ErDiagram,
    Ddl,
    SchemaDiff,
    SqlDiff,
    InsertRow,
    Transfer,
    DeleteConnectionConfirm,
    DataCompare,
    DbSearch,
    TableDesigner,
    DumpRestore,
    ImportWizard,
    ProdConfirm,
    Sessions,
    FindUsages,
    CopyTable,
    NewFolder,
    RenameFolder,
    ManageDatabases,
    ManageSchemas,
    PasswordPrompt,
    GitDiff,
    ExecuteRoutine,
}

/// Ordered stack of open native dialogs.
///
/// Preserves layered flows such as `PasswordPrompt` pushed over `Connect`:
/// popping the prompt reveals `Connect` again without losing its state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ModalStack {
    stack: Vec<NativeDialogKind>,
}

impl ModalStack {
    pub(crate) fn new() -> Self {
        Self { stack: Vec::new() }
    }

    /// Push a dialog on top of the stack without closing lower dialogs.
    /// If `kind` is already on the stack, moves it to the top.
    pub(crate) fn push(&mut self, kind: NativeDialogKind) {
        self.stack.retain(|k| *k != kind);
        self.stack.push(kind);
    }

    /// Clear all stacked dialogs and open `kind` as the sole active dialog.
    #[cfg(test)]
    pub(crate) fn replace(&mut self, kind: NativeDialogKind) {
        self.stack.clear();
        self.stack.push(kind);
    }

    /// Remove and return the topmost dialog, if any.
    #[cfg(test)]
    pub(crate) fn pop(&mut self) -> Option<NativeDialogKind> {
        self.stack.pop()
    }

    /// Remove `kind` wherever it appears on the stack.
    pub(crate) fn remove(&mut self, kind: NativeDialogKind) -> bool {
        let before = self.stack.len();
        self.stack.retain(|k| *k != kind);
        self.stack.len() != before
    }

    pub(crate) fn clear(&mut self) {
        self.stack.clear();
    }

    pub(crate) fn top(&self) -> Option<NativeDialogKind> {
        self.stack.last().copied()
    }

    pub(crate) fn contains(&self, kind: NativeDialogKind) -> bool {
        self.stack.contains(&kind)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.stack.len()
    }
}

#[cfg(test)]
mod tests {
    use super::{ModalStack, NativeDialogKind};

    #[test]
    fn modal_stack_preserves_password_prompt_over_connect() {
        let mut stack = ModalStack::new();
        assert!(stack.is_empty());
        assert_eq!(stack.top(), None);

        stack.replace(NativeDialogKind::Connect);
        assert_eq!(stack.len(), 1);
        assert_eq!(stack.top(), Some(NativeDialogKind::Connect));

        stack.push(NativeDialogKind::PasswordPrompt);
        assert_eq!(stack.len(), 2);
        assert_eq!(stack.top(), Some(NativeDialogKind::PasswordPrompt));
        assert!(stack.contains(NativeDialogKind::Connect));

        assert_eq!(stack.pop(), Some(NativeDialogKind::PasswordPrompt));
        assert_eq!(stack.top(), Some(NativeDialogKind::Connect));
        assert!(!stack.contains(NativeDialogKind::PasswordPrompt));

        assert_eq!(stack.pop(), Some(NativeDialogKind::Connect));
        assert!(stack.is_empty());
    }

    #[test]
    fn modal_stack_push_deduplicates_replace_clears_and_remove_works() {
        let mut stack = ModalStack::new();
        stack.push(NativeDialogKind::Settings);
        stack.push(NativeDialogKind::About);
        stack.push(NativeDialogKind::Settings);
        assert_eq!(stack.len(), 2);
        assert_eq!(stack.top(), Some(NativeDialogKind::Settings));

        assert!(stack.remove(NativeDialogKind::About));
        assert!(!stack.remove(NativeDialogKind::About));
        assert_eq!(stack.top(), Some(NativeDialogKind::Settings));

        stack.replace(NativeDialogKind::ErDiagram);
        assert_eq!(stack.len(), 1);
        assert_eq!(stack.top(), Some(NativeDialogKind::ErDiagram));

        stack.clear();
        assert!(stack.is_empty());
    }
}
