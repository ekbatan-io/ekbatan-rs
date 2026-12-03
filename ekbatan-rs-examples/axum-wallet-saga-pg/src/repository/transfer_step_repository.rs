//! `TransferStepRepository`: its databases, its row mapping and its queries.

use ekbatan::aio::AsyncRepository;
use ekbatan::{AbstractRepository, DbUuid, Error, GenericState, Id, Persistable, repository};
use sea_query::{Condition, Expr, ExprTrait};
use uuid::Uuid;

use crate::model::{TransferStep, TransferStepBuilder, TransferStepName};
use crate::schema::{TransferSteps, TransferStepsRecord};

/// Java's `TransferStepRepository`: an entity repository, unsharded.
#[repository]
pub struct TransferStepRepository;

impl TransferStepRepository {
    /// Java's `existsStep`: whether this step of this transfer already ran.
    pub async fn exists_step(
        &self,
        transfer_id: Uuid,
        step: TransferStepName,
    ) -> Result<bool, Error> {
        AsyncRepository::exists_where(
            self,
            Condition::all()
                .add(Expr::col(TransferSteps::TransferId).eq(transfer_id))
                .add(Expr::col(TransferSteps::Step).eq(step.as_str())),
        )
        .await
    }
}

impl AbstractRepository for TransferStepRepository {
    type Persistable = TransferStep;
    type Record = TransferStepsRecord;

    fn from_record(record: TransferStepsRecord) -> Result<TransferStep, Error> {
        let state = GenericState::parse(&record.state)
            .ok_or_else(|| Error::Mapping(format!("unknown state {:?}", record.state)))?;
        let step = TransferStepName::parse(&record.step)
            .ok_or_else(|| Error::Mapping(format!("unknown transfer step {:?}", record.step)))?;
        TransferStepBuilder::new()
            .id(Id::of(record.id.0))
            .version(record.version)
            .state(state)
            .transfer_id(record.transfer_id.0)
            .step(step)
            .build()
    }

    fn to_record(step: &TransferStep) -> TransferStepsRecord {
        TransferStepsRecord {
            id: DbUuid(step.id().value()),
            version: step.version(),
            state: ekbatan::Entity::state(step).as_str().to_owned(),
            transfer_id: DbUuid(*step.transfer_id()),
            step: step.step().as_str().to_owned(),
        }
    }
}
