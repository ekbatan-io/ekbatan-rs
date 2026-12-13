//! Java's `NotificationRepository`: its databases, its row mapping and its one query.

use diesel::prelude::*;
use ekbatan::aio::AsyncRepository;
use ekbatan::{AbstractRepository, DbUuid, DefaultShard, Error, Id, Persistable, repository};
use uuid::Uuid;

use crate::model::{Notification, NotificationBuilder, NotificationState};
use crate::schema::{NotificationsRecord, notifications};

/// Java's `NotificationRepository`: an entity repository, unsharded (`NoShardingStrategy`).
#[repository]
pub struct NotificationRepository;

impl AbstractRepository for NotificationRepository {
    type Persistable = Notification;
    type Record = NotificationsRecord;

    fn from_record(record: NotificationsRecord) -> Result<Notification, Error> {
        let state = NotificationState::parse(&record.state).ok_or_else(|| {
            Error::Mapping(format!("unknown notification state {:?}", record.state))
        })?;
        NotificationBuilder::new()
            .id(Id::of(record.id.0))
            .version(record.version)
            .state(state)
            .wallet_id(record.wallet_id.0)
            .kind(record.kind)
            .recipient(record.recipient)
            .message(record.message)
            .build()
    }

    fn to_record(notification: &Notification) -> NotificationsRecord {
        NotificationsRecord {
            id: DbUuid(notification.id().value()),
            version: notification.version(),
            state: ekbatan::Entity::state(notification).as_str().to_owned(),
            wallet_id: DbUuid(*notification.wallet_id()),
            kind: notification.kind().clone(),
            recipient: notification.recipient().clone(),
            message: notification.message().clone(),
        }
    }
}

impl NotificationRepository {
    /// Java's `findAllByWalletId`: a wallet's notifications, from the replica.
    pub async fn find_all_by_wallet_id(&self, wallet_id: Uuid) -> Result<Vec<Notification>, Error> {
        let records: Vec<NotificationsRecord> = self
            .readonly_db(DefaultShard)?
            .load(
                notifications::table
                    .filter(notifications::wallet_id.eq(DbUuid(wallet_id)))
                    .filter(notifications::state.ne(NotificationState::Deleted.as_str().to_owned()))
                    .select(NotificationsRecord::as_select()),
            )
            .await?;
        records.into_iter().map(Self::from_record).collect()
    }
}
