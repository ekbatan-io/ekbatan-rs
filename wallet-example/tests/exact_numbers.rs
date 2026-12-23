//! The awkward event keeps every number on every database, from the writer to the handler: a
//! trailing zero, 18 and 50 decimals, 60 digits, an exponent, a negative, a whole number past 64
//! bits, the largest 64-bit one, a double, and text with Persian, an emoji, quotes, a backslash, a
//! newline and a control character, in the event's row, in its `action_params`, in each handler's
//! copy of the row, and in what an async and a blocking handler are given.
//!
//! The text written is Java's and Python's for the same event (`ekbatan-action-event`'s
//! `tests/fixtures/streaming/exact-numbers/input/`, which Java's transforms were given). Known
//! limits, held here as limits: PostgreSQL's `jsonb` sorts the keys, adds spaces and writes `1E-7`
//! out as `0.0000001`, and refuses `\u0000` in text; a `Decimal` field keeps at most 28 digits.

mod common;

use std::str::FromStr;
use std::sync::{Arc, Mutex};

use ekbatan::action::{ActionPlan, ActionRegistry, EventEntityRepository};
use ekbatan::aio::{AsyncActionExecutor, AsyncEventHandler, AsyncRepository};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Dialect, Error, Model, Persistable, ShardedId, SystemClock, action, action_params, model_event,
};
use rust_decimal::Decimal;
use serde_json::{Number, Value};
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{MEXICO, start};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

/// The event's and the params' text, as Java and Python write them for the same values.
const PAYLOAD: &str = include_str!(
    "../../ekbatan-action-event/tests/fixtures/streaming/exact-numbers/input/payload.json"
);
const PARAMS: &str = include_str!(
    "../../ekbatan-action-event/tests/fixtures/streaming/exact-numbers/input/params.json"
);

const TEXT: &str = "Persian: \u{633}\u{644}\u{627}\u{645}, emoji: \u{1f642}, \"q\" \\ \n \u{1}";

/// The awkward event, each value in a type that holds it: a `Decimal` up to its 28 digits,
/// serde_json's `Number` past them.
#[model_event(Wallet)]
pub struct AwkwardEvent {
    pub trailing_zero: Decimal,
    pub eighteen_decimals: Decimal,
    pub fifty_decimals: Number,
    pub sixty_digits: Number,
    pub tiny: Decimal,
    pub negative: Decimal,
    pub huge_whole: u128,
    pub largest_long: i64,
    pub a_double: f64,
    pub text: String,
}

#[action_params]
pub struct AwkwardParams {
    pub wallet_id: ShardedId<Wallet>,
    pub trailing_zero: Decimal,
    pub eighteen_decimals: Decimal,
    pub fifty_decimals: Number,
    pub sixty_digits: Number,
    pub tiny: Decimal,
    pub negative: Decimal,
    pub huge_whole: u128,
    pub largest_long: i64,
    pub a_double: f64,
    pub text: String,
}

impl AwkwardParams {
    fn for_wallet(wallet_id: ShardedId<Wallet>, text: &str) -> Self {
        let decimal = |text: &str| Decimal::from_str(text).unwrap();
        let number = |text: &str| Number::from_str(text).unwrap();
        AwkwardParams {
            wallet_id,
            trailing_zero: decimal("120.50"),
            eighteen_decimals: decimal("0.123456789012345678"),
            fifty_decimals: number("3.14159265358979323846264338327950288419716939937510"),
            sixty_digits: number("123456789012345678901234567890.123456789012345678901234567890"),
            tiny: decimal("0.0000001"),
            negative: decimal("-0.01"),
            huge_whole: 1 << 70,
            largest_long: i64::MAX,
            a_double: 0.1,
            text: text.to_owned(),
        }
    }
}

/// Each value as its own type shows it: what a handler can see.
fn shown(
    values: (
        &Decimal,
        &Decimal,
        &Number,
        &Number,
        &Decimal,
        &Decimal,
        u128,
        i64,
        f64,
        &str,
    ),
) -> Vec<String> {
    let (a, b, c, d, e, f, g, h, i, j) = values;
    vec![
        a.to_string(),
        b.to_string(),
        c.to_string(),
        d.to_string(),
        e.to_string(),
        f.to_string(),
        g.to_string(),
        h.to_string(),
        format!("{i:?}"),
        j.to_owned(),
    ]
}

fn event_shown(e: &AwkwardEvent) -> Vec<String> {
    shown((
        &e.trailing_zero,
        &e.eighteen_decimals,
        &e.fifty_decimals,
        &e.sixty_digits,
        &e.tiny,
        &e.negative,
        e.huge_whole,
        e.largest_long,
        e.a_double,
        &e.text,
    ))
}

fn params_shown(p: &AwkwardParams) -> Vec<String> {
    shown((
        &p.trailing_zero,
        &p.eighteen_decimals,
        &p.fifty_decimals,
        &p.sixty_digits,
        &p.tiny,
        &p.negative,
        p.huge_whole,
        p.largest_long,
        p.a_double,
        &p.text,
    ))
}

/// What a handler must be given: every value as written (`1E-7` is the `Decimal` 0.0000001).
fn as_written() -> Vec<String> {
    [
        "120.50",
        "0.123456789012345678",
        "3.14159265358979323846264338327950288419716939937510",
        "123456789012345678901234567890.123456789012345678901234567890",
        "0.0000001",
        "-0.01",
        "1180591620717411303424",
        "9223372036854775807",
        "0.1",
        TEXT,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Puts the awkward event on a wallet: the wallet as it was, with the event.
struct AwkwardAction {
    wallet_repository: Arc<WalletRepository>,
}

#[action]
impl AwkwardAction {
    async fn perform(
        &self,
        plan: &mut ActionPlan,
        params: &AwkwardParams,
    ) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id).await?;
        let p = params.clone();
        let noted = wallet
            .copy()
            .with_event(AwkwardEvent {
                trailing_zero: p.trailing_zero,
                eighteen_decimals: p.eighteen_decimals,
                fifty_decimals: p.fifty_decimals,
                sixty_digits: p.sixty_digits,
                tiny: p.tiny,
                negative: p.negative,
                huge_whole: p.huge_whole,
                largest_long: p.largest_long,
                a_double: p.a_double,
                text: p.text,
            })
            .build()?;
        plan.update(noted)
    }
}

type Seen = Arc<Mutex<Vec<(&'static str, Vec<String>, String)>>>;

/// Records what it is given, awaited.
struct AsyncRecorder {
    seen: Seen,
}

impl AsyncEventHandler for AsyncRecorder {
    type Event = AwkwardEvent;

    fn name(&self) -> String {
        "awkward-async".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<AwkwardEvent>) -> Result<(), Error> {
        self.seen.lock().unwrap().push((
            "async",
            event_shown(&envelope.event),
            envelope.action_params,
        ));
        Ok(())
    }
}

/// Records what it is given, as a plain `fn`.
struct BlockingRecorder {
    seen: Seen,
}

impl ekbatan::blocking::EventHandler for BlockingRecorder {
    type Event = AwkwardEvent;

    fn name(&self) -> String {
        "awkward-blocking".to_owned()
    }

    fn handle(&self, envelope: EventEnvelope<AwkwardEvent>) -> Result<(), Error> {
        self.seen.lock().unwrap().push((
            "blocking",
            event_shown(&envelope.event),
            envelope.action_params,
        ));
        Ok(())
    }
}

/// `text` with PostgreSQL's `jsonb` view of a number: the exponent written out.
fn as_jsonb_keeps_it(text: &str) -> Value {
    serde_json::from_str(&text.replace(":1E-7,", ":0.0000001,")).unwrap()
}

async fn run(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("io.example.wallet")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .with_action(AwkwardAction {
                    wallet_repository: wallets.clone(),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .build(),
        )
        .build()
        .unwrap();

    let wallet: Wallet = executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: Some("MX".to_owned()),
                owner_id: Uuid::new_v4(),
                currency: "MXN".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await
        .unwrap();
    executor
        .execute::<AwkwardAction>(None, AwkwardParams::for_wallet(*wallet.id(), TEXT))
        .await
        .unwrap();

    // The row: Java's and Python's text for the same event.
    let payload = PAYLOAD.trim_end().replace(
        "\"modelId\":\"wallet-1\"",
        &format!("\"modelId\":\"{}\"", wallet.id()),
    );
    let params = format!(
        "{{\"walletId\":{},{}",
        ekbatan::json::to_string(wallet.id()).unwrap(),
        &PARAMS.trim_end()[1..]
    );
    let mut db = registry.primary(MEXICO).unwrap();
    let row = EventEntityRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.event_type.as_deref() == Some("AwkwardEvent"))
        .unwrap();
    let stored_payload = row.payload.clone().unwrap();
    if dialect == Dialect::Postgres {
        // jsonb keeps every digit, but in its own layout: keys sorted, spaces added, an exponent
        // written out.
        assert_eq!(
            serde_json::from_str::<Value>(&stored_payload).unwrap(),
            as_jsonb_keeps_it(&payload)
        );
        assert_eq!(
            serde_json::from_str::<Value>(&row.action_params).unwrap(),
            as_jsonb_keeps_it(&params)
        );
        assert!(
            stored_payload.contains("\"trailingZero\": 120.50")
                && stored_payload.contains("\"tiny\": 0.0000001"),
            "{stored_payload}"
        );
        say("jsonb keeps every digit, in its own layout");
    } else {
        assert_eq!(stored_payload, payload);
        assert_eq!(row.action_params, params);
        say("the row keeps the text byte for byte");
    }

    // Each handler's copy of the row, and what each handler is given.
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(AsyncRecorder { seen: seen.clone() })
            .with_handler(BlockingRecorder { seen: seen.clone() })
            .build()
            .unwrap()
    };
    assert!(
        EventFanoutJob::new(registry.clone(), handlers())
            .drain_one_round()
            .await
            .unwrap()
    );
    let copies: Vec<_> = EventNotificationRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.event_type == "AwkwardEvent")
        .collect();
    assert_eq!(copies.len(), 2);
    for copy in &copies {
        assert_eq!(copy.payload.as_deref(), Some(&*stored_payload));
        assert_eq!(copy.action_params, row.action_params);
    }
    say("each handler's copy is the row, byte for byte");

    assert!(
        EventHandlingJob::new(registry.clone(), handlers())
            .drain_one_round()
            .await
            .unwrap()
    );
    let mut seen = seen.lock().unwrap().clone();
    seen.sort_by_key(|(kind, ..)| *kind);
    assert_eq!(seen.len(), 2);
    for (kind, event, action_params) in &seen {
        assert_eq!(event, &as_written(), "{kind}");
        assert_eq!(action_params, &row.action_params, "{kind}");
        let typed: AwkwardParams = serde_json::from_str(action_params).unwrap();
        assert_eq!(params_shown(&typed), as_written(), "{kind}");
    }
    say("the async and the blocking handler are given every value as written");

    // `\u0000` in text: jsonb refuses it; the other databases keep it.
    let zero = executor
        .execute::<AwkwardAction>(None, AwkwardParams::for_wallet(*wallet.id(), "a\u{0}b"))
        .await;
    if dialect == Dialect::Postgres {
        let refused = zero.unwrap_err().to_string();
        assert!(
            refused.contains("unsupported Unicode escape sequence"),
            "{refused}"
        );
        say("jsonb refuses \\u0000 in text: the action fails");
    } else {
        zero.unwrap();
        let kept = EventEntityRepository::find_all(&mut db)
            .await
            .unwrap()
            .into_iter()
            .filter_map(|row| row.payload)
            .any(|payload| payload.contains(r#""text":"a\u0000b""#));
        assert!(kept);
        say("\\u0000 in text is kept");
    }
}

/// A `Decimal` keeps at most 28 digits: past them it rounds the fraction, or refuses a number
/// whose whole part alone is too long. The app's choice of type, not the framework's: the event
/// above keeps those values in serde_json's `Number`.
#[test]
fn a_decimal_holds_28_digits() {
    let fifty: Decimal =
        serde_json::from_str("3.14159265358979323846264338327950288419716939937510").unwrap();
    assert_eq!(fifty.to_string(), "3.1415926535897932384626433833");
    assert!(
        serde_json::from_str::<Decimal>(
            "123456789012345678901234567890.123456789012345678901234567890"
        )
        .is_err()
    );
}
