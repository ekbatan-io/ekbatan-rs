//! A task whatever the type of its data: Java's `Task<?>`, as the resolver (and later the
//! scheduler) holds the tasks it knows.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{HasTaskName, Task};

/// A task of any data type: Java's `Task<?>`. Made from a typed task with [`AnyTask::of`]; cheap
/// to clone (the task is shared).
#[derive(Clone)]
pub struct AnyTask {
    task: Arc<dyn Erased>,
}

impl AnyTask {
    /// The task, with its data type hidden. `T` is found from the task's type
    /// (`AnyTask::of(one_time_task)`).
    pub fn of<T, K>(task: K) -> Self
    where
        K: Task<T> + 'static,
        T: Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        AnyTask {
            task: Arc::new(Typed {
                task,
                data: PhantomData,
            }),
        }
    }

    pub fn name(&self) -> &str {
        self.task.name()
    }

    pub fn default_priority(&self) -> i32 {
        self.task.default_priority()
    }
}

impl HasTaskName for AnyTask {
    fn task_name(&self) -> &str {
        self.task.name()
    }
}

impl fmt::Debug for AnyTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AnyTask(name={})", self.name())
    }
}

/// What the scheduler asks of a task without knowing its data type.
trait Erased: Send + Sync {
    fn name(&self) -> &str;
    fn default_priority(&self) -> i32;
}

/// A typed task behind [`Erased`]. `fn() -> T` keeps it `Send` and `Sync` whatever `T` is.
struct Typed<T, K> {
    task: K,
    data: PhantomData<fn() -> T>,
}

impl<T, K> Erased for Typed<T, K>
where
    K: Task<T>,
    T: 'static,
{
    fn name(&self) -> &str {
        self.task.task_name()
    }

    fn default_priority(&self) -> i32 {
        self.task.default_priority()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::helper::Tasks;
    use crate::task::{Priority, TaskResult};

    #[test]
    fn it_keeps_the_task_s_name_and_default_priority() {
        let one_time = Tasks::one_time_with_data::<i32>("numbers")
            .default_priority(Priority::LOW)
            .execute(|_, _| async { TaskResult::Ok(()) });
        let any = AnyTask::of(one_time);
        assert_eq!(any.name(), "numbers");
        assert_eq!(any.task_name(), "numbers");
        assert_eq!(any.default_priority(), Priority::LOW);
        assert_eq!(format!("{any:?}"), "AnyTask(name=numbers)");
    }

    #[test]
    fn a_shared_task_and_tasks_of_different_data_types_sit_side_by_side() {
        let recurring = Arc::new(
            Tasks::recurring(
                "ticks",
                crate::task::schedule::FixedDelay::of_seconds(1).unwrap(),
            )
            .execute(|_, _| async { TaskResult::Ok(()) }),
        );
        let tasks = [
            AnyTask::of(recurring.clone()),
            AnyTask::of(
                Tasks::one_time_with_data::<String>("texts")
                    .execute(|_, _| async { TaskResult::Ok(()) }),
            ),
        ];
        let names: Vec<_> = tasks.iter().map(AnyTask::name).collect();
        assert_eq!(names, ["ticks", "texts"]);
        assert_eq!(tasks[0].default_priority(), Priority::HIGH);
        let copy = tasks[1].clone();
        assert_eq!(copy.name(), "texts");
    }
}
