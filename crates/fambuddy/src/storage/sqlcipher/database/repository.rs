use super::transaction::SqlCipherTransaction;
use crate::application::contracts::PairedPhone;
use crate::{
    application::repository::{Repository, Transaction},
    domain::Error,
};
use rusqlite::{Connection, TransactionBehavior};

pub struct Store {
    pub(crate) db: Connection,
}

impl Repository for Store {
    fn begin(&mut self) -> Result<Box<dyn Transaction + '_>, Error> {
        let database = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Ok(Box::new(SqlCipherTransaction(database)))
    }
    fn pair_phone(&mut self, code: &str) -> Result<PairedPhone, Error> {
        Store::pair_phone(self, code)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}
