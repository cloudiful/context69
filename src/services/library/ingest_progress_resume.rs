#[derive(Debug)]
pub(super) struct ResumeChunkProgress {
    next_batch_index: usize,
    batch_index: usize,
    completed_chunks: usize,
}

impl ResumeChunkProgress {
    pub(super) fn new(next_batch_index: usize) -> Self {
        Self {
            next_batch_index,
            batch_index: 0,
            completed_chunks: 0,
        }
    }

    pub(super) fn observe_batch(&mut self, chunk_count: usize) -> bool {
        let already_checkpointed = self.batch_index < self.next_batch_index;
        self.batch_index += 1;
        if already_checkpointed {
            self.completed_chunks += chunk_count;
        }
        already_checkpointed
    }

    pub(super) fn completed_chunks(&self) -> usize {
        self.completed_chunks
    }

    pub(super) fn record_persisted_batch(&mut self, chunk_count: usize) {
        self.completed_chunks += chunk_count;
    }
}
