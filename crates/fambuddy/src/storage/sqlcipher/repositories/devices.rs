use super::credentials::*;
use crate::{
    application::models::{Device, ScreenPinRecord},
    domain::{
        screen_pin::Attempts,
        updates::{UpdateState, Updates},
        Error,
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;
pub(crate) fn device(db: &Connection, id: Uuid) -> Result<Device, Error> {
    let row = db
        .query_row(
            "SELECT family,wake_word,muted,camera_enabled,captions_enabled,screen_pin IS NOT NULL,
                    auto_update,installed_version,available_version,update_state,update_requested,
                    license,ai_mode,
                    EXISTS(SELECT 1 FROM device_providers p WHERE p.device=devices.id)
                    OR EXISTS(SELECT 1 FROM providers p WHERE p.family=devices.family),
                    screen_reported,screen_volume,screen_theme,screen_muted,screen_request,name,
                    enrollment
             FROM devices WHERE id=?1 AND revoked=0",
            params![id.to_string()],
            |r| {
                let family: String = r.get(0)?;
                let device = Device {
                    id,
                    family: Uuid::nil(),
                    wake_word: r.get(1)?,
                    muted: r.get(2)?,
                    camera_enabled: r.get(3)?,
                    captions_enabled: r.get(4)?,
                    screen_pin_set: r.get(5)?,
                    updates: Updates {
                        automatic: r.get(6)?,
                        installed: r.get(7)?,
                        available: r.get(8)?,
                        state: UpdateState::from_code(r.get(9)?),
                        requested: r.get(10)?,
                    },
                    license_token: r.get(11)?,
                    ai_mode: crate::domain::local_ai::AiMode::from_code(r.get(12)?),
                    provider_configured: r.get(13)?,
                    screen: crate::domain::screen::Screen {
                        reported: r.get(14)?,
                        volume: r.get(15)?,
                        theme: crate::domain::screen::ScreenTheme::from_code(r.get(16)?),
                        muted: r.get(17)?,
                        // An unreadable waiting change is dropped, never applied.
                        request: r
                            .get::<_, Option<String>>(18)?
                            .and_then(|json| serde_json::from_str(&json).ok()),
                    },
                    name: r.get(19)?,
                    // An unreadable request is dropped, never acted on.
                    enrollment: r
                        .get::<_, Option<String>>(20)?
                        .and_then(|json| serde_json::from_str(&json).ok()),
                };
                Ok((family, device))
            },
        )
        .optional()?;
    let (family, device) = row.ok_or(Error::Forbidden)?;
    Ok(Device {
        family: uuid(family)?,
        ..device
    })
}
pub(crate) fn authenticate_device(db: &Connection, token: &str) -> Result<Device, Error> {
    let id: String = db
        .query_row(
            "SELECT id FROM devices WHERE token_hash=?1 AND revoked=0",
            params![hash(token, "vrd_")?],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::Forbidden)?;
    device(db, uuid(id)?)
}

use super::devices;
use super::transaction::SqlCipherTransaction;
use crate::application::{
    contracts::{Settings, Speaker, VoiceLabel},
    repository::DeviceRepository,
};
use crate::domain::asker::{self, AskerRole};

impl DeviceRepository for SqlCipherTransaction<'_> {
    fn devices(&self, family: Uuid) -> Result<Vec<Device>, Error> {
        let mut statement = self
            .0
            .prepare("SELECT id FROM devices WHERE family=?1 AND revoked=0 ORDER BY id")?;
        let ids =
            statement.query_map(params![family.to_string()], |row| row.get::<_, String>(0))?;
        ids.map(|id| self.device(uuid(id?)?)).collect()
    }
    fn device(&self, id: Uuid) -> Result<Device, Error> {
        devices::device(&self.0, id)
    }
    fn authenticate_device(&self, token: &str) -> Result<Device, Error> {
        devices::authenticate_device(&self.0, token)
    }
    fn store_camera(&self, device: Uuid, enabled: bool) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET camera_enabled=?2 WHERE id=?1 AND revoked=0",
            params![device.to_string(), enabled],
        )?;
        Ok(())
    }
    fn store_captions(&self, device: Uuid, enabled: bool) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET captions_enabled=?2 WHERE id=?1 AND revoked=0",
            params![device.to_string(), enabled],
        )?;
        Ok(())
    }
    fn store_screen_pin(&self, device: Uuid, hash: Option<&str>) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET screen_pin=?2,screen_pin_failures=0,screen_pin_locked_until=0
             WHERE id=?1 AND revoked=0",
            params![device.to_string(), hash],
        )?;
        Ok(())
    }
    fn screen_pin(&self, device: Uuid) -> Result<Option<ScreenPinRecord>, Error> {
        let row: Option<(Option<String>, u32, i64)> = self
            .0
            .query_row(
                "SELECT screen_pin,screen_pin_failures,screen_pin_locked_until
                 FROM devices WHERE id=?1 AND revoked=0",
                params![device.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (hash, failures, locked_until) = row.ok_or(Error::Forbidden)?;
        Ok(hash.map(|hash| ScreenPinRecord {
            hash,
            attempts: Attempts {
                failures,
                locked_until,
            },
        }))
    }
    fn store_screen_pin_attempts(&self, device: Uuid, attempts: &Attempts) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET screen_pin_failures=?2,screen_pin_locked_until=?3
             WHERE id=?1 AND revoked=0",
            params![device.to_string(), attempts.failures, attempts.locked_until],
        )?;
        Ok(())
    }
    fn store_updates(&self, device: Uuid, updates: &Updates) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET auto_update=?2,installed_version=?3,available_version=?4,
                    update_state=?5,update_requested=?6
             WHERE id=?1 AND revoked=0",
            params![
                device.to_string(),
                updates.automatic,
                updates.installed,
                updates.available,
                updates.state.code(),
                updates.requested
            ],
        )?;
        Ok(())
    }
    fn store_screen(
        &self,
        device: Uuid,
        screen: &crate::domain::screen::Screen,
    ) -> Result<(), Error> {
        let request = screen
            .request
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| Error::Storage)?;
        self.0.execute(
            "UPDATE devices SET screen_reported=?2,screen_volume=?3,screen_theme=?4,
                    screen_muted=?5,screen_request=?6
             WHERE id=?1 AND revoked=0",
            params![
                device.to_string(),
                screen.reported,
                screen.volume,
                screen.theme.code(),
                screen.muted,
                request
            ],
        )?;
        Ok(())
    }
    fn store_license(&self, device: Uuid, token: Option<&str>) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET license=?2 WHERE id=?1 AND revoked=0",
            params![device.to_string(), token],
        )?;
        Ok(())
    }
    fn store_ai_mode(
        &self,
        device: Uuid,
        mode: crate::domain::local_ai::AiMode,
    ) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET ai_mode=?2 WHERE id=?1 AND revoked=0",
            params![device.to_string(), mode.code()],
        )?;
        Ok(())
    }
    fn store_settings(&self, settings: &Settings) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET wake_word=?2,muted=?3 WHERE id=?1",
            params![
                settings.device.to_string(),
                settings.wake_word,
                settings.muted
            ],
        )?;
        Ok(())
    }
    fn store_revoked_device(&self, id: Uuid) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET revoked=1 WHERE id=?1",
            params![id.to_string()],
        )?;
        Ok(())
    }
    fn cancel_device_activity(&self, id: Uuid) -> Result<(), Error> {
        self.cancel_device(id)
    }
    fn remove_video_talks(&self, device: Uuid) -> Result<(), Error> {
        self.0.execute(
            "DELETE FROM talks WHERE device=?1 AND video=1",
            params![device.to_string()],
        )?;
        Ok(())
    }
    fn voices(&self, device: Uuid) -> Result<Vec<Speaker>, Error> {
        let mut statement = self
            .0
            .prepare("SELECT id,samples FROM speakers WHERE device=?1")?;
        let rows = statement.query_map(params![device.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (id, samples) = row?;
            Ok(Speaker {
                id: uuid(id)?,
                samples: serde_json::from_str(&samples).map_err(|_| Error::Storage)?,
            })
        })
        .collect()
    }
    fn enrolled(&self, device: Uuid, speaker: Uuid) -> Result<bool, Error> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM speakers WHERE id=?1 AND device=?2)",
            params![speaker.to_string(), device.to_string()],
            |row| row.get(0),
        )?)
    }
    fn voice_labels(&self, device: Uuid) -> Result<Vec<VoiceLabel>, Error> {
        let mut statement = self
            .0
            .prepare("SELECT id,label_name,label_role FROM speakers WHERE device=?1 ORDER BY id")?;
        let rows = statement.query_map(params![device.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i32>(2)?,
            ))
        })?;
        rows.map(|row| {
            let (id, name, role) = row?;
            Ok(VoiceLabel {
                device,
                speaker: uuid(id)?,
                name,
                role: AskerRole::from_code(role),
            })
        })
        .collect()
    }
    fn store_enrollment(
        &self,
        device: Uuid,
        enrollment: &crate::domain::enrollment::Enrollment,
    ) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET enrollment=?2 WHERE id=?1 AND revoked=0",
            params![
                device.to_string(),
                serde_json::to_string(enrollment).map_err(|_| Error::Invalid)?
            ],
        )?;
        Ok(())
    }
    fn rename(&self, device: Uuid, name: &str) -> Result<(), Error> {
        self.0.execute(
            "UPDATE devices SET name=?2 WHERE id=?1 AND revoked=0",
            params![device.to_string(), name],
        )?;
        Ok(())
    }
    fn remove_voice(&self, device: Uuid, speaker: Uuid) -> Result<(), Error> {
        let count = self.0.execute(
            "DELETE FROM speakers WHERE id=?1 AND device=?2",
            params![speaker.to_string(), device.to_string()],
        )?;
        if count != 1 {
            return Err(Error::Forbidden);
        }
        // A forgotten voice leaves no conversation behind.
        self.0.execute(
            "DELETE FROM conversation_exchanges WHERE speaker=?1 AND device=?2",
            params![speaker.to_string(), device.to_string()],
        )?;
        Ok(())
    }
    fn store_voice_label(
        &self,
        device: Uuid,
        speaker: Uuid,
        label: &asker::VoiceLabel,
    ) -> Result<(), Error> {
        let count = self.0.execute(
            "UPDATE speakers SET label_name=?3,label_role=?4 WHERE id=?1 AND device=?2",
            params![
                speaker.to_string(),
                device.to_string(),
                label.name,
                label.role.code()
            ],
        )?;
        if count != 1 {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
