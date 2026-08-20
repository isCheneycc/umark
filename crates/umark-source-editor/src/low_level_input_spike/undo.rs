use super::transaction::SpikeTransaction;

#[derive(Debug, Default)]
pub struct UndoHistory {
    undo_stack: Vec<SpikeTransaction>,
    redo_stack: Vec<SpikeTransaction>,
}

impl UndoHistory {
    pub fn push_new(&mut self, transaction: SpikeTransaction) {
        self.undo_stack.push(transaction);
        self.redo_stack.clear();
    }

    pub fn pop_undo(&mut self) -> Option<SpikeTransaction> {
        self.undo_stack.pop()
    }

    pub fn push_undo(&mut self, transaction: SpikeTransaction) {
        self.undo_stack.push(transaction);
    }

    pub fn pop_redo(&mut self) -> Option<SpikeTransaction> {
        self.redo_stack.pop()
    }

    pub fn push_redo(&mut self, transaction: SpikeTransaction) {
        self.redo_stack.push(transaction);
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}
