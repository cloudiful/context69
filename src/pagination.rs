use anyhow::{Result, anyhow};
use context69_contracts::Pagination;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageBounds {
    pub page: u32,
    pub page_size: u32,
    pub offset: i64,
}

impl PageBounds {
    pub(crate) fn new(page: u32, page_size: u32) -> Result<Self> {
        Ok(Self {
            page,
            page_size,
            offset: Pagination::offset(page, page_size)?,
        })
    }

    pub(crate) fn pagination(self, total: i64) -> Result<Pagination> {
        let total = u64::try_from(total).map_err(|_| anyhow!("negative page count"))?;
        Pagination::try_new(self.page, self.page_size, total)
    }
}
