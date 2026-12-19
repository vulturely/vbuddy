use super::turns;
use crate::{application::repository::Transaction, domain::Error};
use rusqlite::params;
use uuid::Uuid;
pub(in crate::storage::sqlcipher) struct SqlCipherTransaction<'a>(pub rusqlite::Transaction<'a>);
impl Transaction for SqlCipherTransaction<'_> {
    fn commit(self: Box<Self>) -> Result<(), Error> {
        self.0.commit()?;
        Ok(())
    }
    fn prune(&self) -> Result<(), Error> {
        turns::prune(&self.0)
    }
}

impl SqlCipherTransaction<'_> {
    pub(in crate::storage::sqlcipher) fn cancel_device(&self, id: Uuid) -> Result<(), Error> {
        self.0.execute(
            "UPDATE turns SET completed=1,body=NULL,stage='Cancelled' WHERE device=?1",
            params![id.to_string()],
        )?;
        self.0
            .execute("DELETE FROM talks WHERE device=?1", params![id.to_string()])?;
        // Muting or revoking a device ends its conversations.
        self.0.execute(
            "DELETE FROM conversation_exchanges WHERE device=?1",
            params![id.to_string()],
        )?;
        Ok(())
    }
}
