//! `Id` and `ShardedId` sort as Java's do (`UUID.compareTo`: each 64-bit half a signed number),
//! checked against 400 UUIDs Java sorted (`fixtures/java_uuid_order/`, its README says how).

use ekbatan::{Id, ShardIdentifier, ShardedId};
use uuid::Uuid;

struct Wallet;

fn lines(name: &str) -> Vec<Uuid> {
    let path = format!(
        "{}/tests/fixtures/java_uuid_order/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect()
}

#[test]
fn ids_sort_as_javas_do() {
    let java = lines("sorted_by_java.txt");

    let mut ids: Vec<Id<Wallet>> = lines("input.txt").into_iter().map(Id::of).collect();
    ids.sort();
    let sorted: Vec<Uuid> = ids.iter().map(Id::value).collect();
    assert_eq!(sorted, java);

    let mut sharded: Vec<ShardedId<Wallet>> = lines("input.txt")
        .into_iter()
        .map(ShardedId::from_uuid)
        .collect();
    sharded.sort();
    let sorted: Vec<Uuid> = sharded.iter().map(ShardedId::uuid).collect();
    assert_eq!(sorted, java);
}

#[test]
fn not_the_byte_order_but_the_order_they_were_made_in() {
    let high: Id<Wallet> = Id::of("80000000-0000-4000-8000-000000000000".parse().unwrap());
    let low: Id<Wallet> = Id::of("00000000-0000-4000-8000-000000000000".parse().unwrap());
    assert!(
        high < low,
        "a first digit of 8 to f comes first, as in Java"
    );
    assert!(
        high.value() > low.value(),
        "the uuid crate's own order is the bytes'"
    );

    let shard = ShardIdentifier {
        group: 1,
        member: 0,
    };
    let first = ShardedId::<Wallet>::generate(shard);
    std::thread::sleep(std::time::Duration::from_millis(2));
    let second = ShardedId::<Wallet>::generate(shard);
    assert!(
        first < second,
        "ids of one shard come in the order they were made"
    );
}
