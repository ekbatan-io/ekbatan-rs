//! The listing query: Java's `QueryBuilder` and `AndCondition`, with the conditions
//! `JdbcTaskRepository` builds it from.

use super::customization::JdbcCustomization;
use super::sql::{Statement, Value};
use crate::Instant;

/// A condition of a `where` clause, and the values its `?`s take: Java's `AndCondition`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AndCondition {
    query_part: String,
    values: Vec<Value>,
}

impl AndCondition {
    pub(crate) fn new(query_part: impl Into<String>, values: Vec<Value>) -> Self {
        AndCondition {
            query_part: query_part.into(),
            values,
        }
    }

    pub(crate) fn query_part(&self) -> &str {
        &self.query_part
    }

    pub(crate) fn values(&self) -> &[Value] {
        &self.values
    }

    /// Java's `PickedCondition`.
    pub(crate) fn picked(value: bool) -> Self {
        Self::new("picked = ?", vec![Value::Bool(value)])
    }

    /// Java's `TaskCondition`.
    pub(crate) fn task(task_name: &str) -> Self {
        Self::new("task_name = ?", vec![Value::Text(task_name.to_owned())])
    }

    /// Java's `UnresolvedFilter`: none of these task names. `None` when there are none (the
    /// filter is not active).
    pub(crate) fn unresolved(task_names: &[String]) -> Option<Self> {
        if task_names.is_empty() {
            return None;
        }
        let placeholders = vec!["?"; task_names.len()].join(",");
        Some(Self::new(
            format!("task_name not in ({placeholders})"),
            task_names.iter().cloned().map(Value::Text).collect(),
        ))
    }

    /// Java's `ExecutionTimeAfterCondition`: after the execution at `execution_time` with id
    /// `task_instance_id`, in the order of the listing (time, then id).
    pub(crate) fn execution_time_after(execution_time: Instant, task_instance_id: &str) -> Self {
        Self::new(
            "(execution_time >= ? AND (execution_time > ? OR task_instance > ?))",
            vec![
                Value::Instant(execution_time),
                Value::Instant(execution_time),
                Value::Text(task_instance_id.to_owned()),
            ],
        )
    }

    /// Java's `ExecutionTimeBeforeCondition`.
    pub(crate) fn execution_time_before(execution_time: Instant, task_instance_id: &str) -> Self {
        Self::new(
            "(execution_time <= ? AND (execution_time < ? OR task_instance < ?))",
            vec![
                Value::Instant(execution_time),
                Value::Instant(execution_time),
                Value::Text(task_instance_id.to_owned()),
            ],
        )
    }
}

/// `select * from <table>`, with conditions, an order and a limit: Java's `QueryBuilder`.
#[derive(Clone, Debug)]
pub(crate) struct QueryBuilder {
    table_name: String,
    and_conditions: Vec<AndCondition>,
    order_by: Option<String>,
    limit: Option<usize>,
}

impl QueryBuilder {
    pub(crate) fn select_from_table(table_name: &str) -> Self {
        QueryBuilder {
            table_name: table_name.to_owned(),
            and_conditions: Vec::new(),
            order_by: None,
            limit: None,
        }
    }

    pub(crate) fn and_condition(mut self, and_condition: AndCondition) -> Self {
        self.and_conditions.push(and_condition);
        self
    }

    pub(crate) fn order_by(mut self, order_by: &str) -> Self {
        self.order_by = Some(order_by.to_owned());
        self
    }

    pub(crate) fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Java's `getQuery`.
    pub(crate) fn query(&self) -> String {
        let mut query = format!("select * from {}", self.table_name);
        if !self.and_conditions.is_empty() {
            query.push_str(" where ");
            let parts: Vec<&str> = self
                .and_conditions
                .iter()
                .map(AndCondition::query_part)
                .collect();
            query.push_str(&parts.join(" and "));
        }
        if let Some(order_by) = &self.order_by {
            query.push_str(" order by ");
            query.push_str(order_by);
        }
        if let Some(limit) = self.limit {
            query.push_str(&JdbcCustomization::query_limit_part(limit));
        }
        query
    }

    /// The query and its values (Java's `getPreparedStatementSetter`).
    pub(crate) fn statement(&self) -> Statement {
        Statement::new(self.query()).values(
            self.and_conditions
                .iter()
                .flat_map(|condition| condition.values().iter().cloned()),
        )
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;

    fn normalize(query: &str) -> String {
        query.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn field(name: &str, value: &str) -> AndCondition {
        AndCondition::new(format!("{name}=?"), vec![Value::Text(value.to_owned())])
    }

    #[test]
    fn it_builds_the_query_java_builds() {
        // Java's QueryBuilderTest
        let query = |builder: QueryBuilder| normalize(&builder.query());
        assert_eq!(
            query(QueryBuilder::select_from_table("table1")),
            "select * from table1"
        );
        assert_eq!(
            query(QueryBuilder::select_from_table("table1").order_by("c1 asc")),
            "select * from table1 order by c1 asc"
        );
        assert_eq!(
            query(QueryBuilder::select_from_table("table1").and_condition(field("field1", "a"))),
            "select * from table1 where field1=?"
        );
        assert_eq!(
            query(
                QueryBuilder::select_from_table("table1")
                    .and_condition(field("field1", "a"))
                    .and_condition(field("field2", "b"))
            ),
            "select * from table1 where field1=? and field2=?"
        );
        assert_eq!(
            query(QueryBuilder::select_from_table("table1").limit(7)),
            "select * from table1 LIMIT 7"
        );
    }

    #[test]
    fn the_values_follow_the_conditions_in_order() {
        let statement = QueryBuilder::select_from_table("t")
            .and_condition(field("a", "1"))
            .and_condition(AndCondition::picked(true))
            .and_condition(field("b", "2"))
            .statement();
        assert_eq!(
            statement.values,
            [
                Value::Text("1".into()),
                Value::Bool(true),
                Value::Text("2".into())
            ]
        );
    }

    #[test]
    fn the_unresolved_filter_is_active_only_with_names() {
        assert_eq!(AndCondition::unresolved(&[]), None);
        let filter = AndCondition::unresolved(&["a".into(), "b".into()]).unwrap();
        assert_eq!(filter.query_part(), "task_name not in (?,?)");
        assert_eq!(
            filter.values(),
            [Value::Text("a".into()), Value::Text("b".into())]
        );
    }

    #[test]
    fn the_paging_conditions_are_java_s() {
        let time = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let after = AndCondition::execution_time_after(time, "id-3");
        assert_eq!(
            after.query_part(),
            "(execution_time >= ? AND (execution_time > ? OR task_instance > ?))"
        );
        assert_eq!(
            after.values(),
            [
                Value::Instant(time),
                Value::Instant(time),
                Value::Text("id-3".into())
            ]
        );
        let before = AndCondition::execution_time_before(time, "id-3");
        assert_eq!(
            before.query_part(),
            "(execution_time <= ? AND (execution_time < ? OR task_instance < ?))"
        );
        assert_eq!(AndCondition::task("t").query_part(), "task_name = ?");
        assert_eq!(AndCondition::picked(false).values(), [Value::Bool(false)]);
    }
}
