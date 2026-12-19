// The round trip's forced types, read by `build.rs` and by the tests (`include!`): the module
// the tests generate on each database comes from the same rules as the one the crate compiles.

/// `schemagen` with the round trip's forced types, in the order they are tried.
fn with_forced_types(schemagen: ekbatan_schemagen::Schemagen) -> ekbatan_schemagen::Schemagen {
    use ekbatan_schemagen::{ForcedType, Kind, Nullability};
    schemagen
        // A kind of the crate's own, before the built-in Instant: a wall-clock time.
        .forced_type(ForcedType::kind(Kind::LocalDateTime).include_expression("local_at"))
        // A converter over the built-in Instant, picked by table and type, one column left out.
        .forced_type(
            ForcedType::converter("crate::Deadline")
                .include_expression(r"items\..*")
                .include_types("TIMESTAMP|DATETIME")
                .exclude_expression("created_at"),
        )
        // The same over a TIMESTAMPTZ (PostgreSQL's `moments` only).
        .forced_type(
            ForcedType::converter("crate::Deadline")
                .include_expression(r"moments\.deadline")
                .ignore_unused(),
        )
        // A converter over a decimal.
        .forced_type(ForcedType::converter("crate::Money").include_expression(r"items\.price"))
        // A converter that can refuse a value.
        .forced_type(ForcedType::converter("crate::Sku").include_types(r"VARCHAR\(16\)"))
        // A converter on the columns that allow NULL only.
        .forced_type(
            ForcedType::converter("crate::Note")
                .include_types(r"VARCHAR\(255\)")
                .nullability(Nullability::Null),
        )
        // A converter over the built-in JSON value: a typed payload.
        .forced_type(ForcedType::converter("crate::Details").include_expression("details"))
        // A type of the crate's own with its own Diesel SQL type.
        .forced_type(
            ForcedType::new("crate::Label")
                .sql_type("Text")
                .include_expression("label"),
        )
        // PostgreSQL's plain JSON as a value (the built-in takes JSONB only there).
        .forced_type(
            ForcedType::kind(Kind::Json)
                .include_expression(r"moments\.doc_value")
                .ignore_unused(),
        )
        // A rule for columns still to come: no warning.
        .forced_type(
            ForcedType::kind(Kind::Text)
                .include_expression("no_such_column")
                .ignore_unused(),
        )
}
