//! Explicit protobuf mappings for task operations.

mod change;
mod claim;
mod get;
pub mod group;
mod inspection;
mod request;
mod response;
pub use change::DecodeTaskChangeError;
pub use claim::{claim_granted, claim_held, claim_released, claim_task_request};
pub use get::DecodeGetTaskResponseError;
pub use inspection::{DecodeGetTaskInspectionResponseError, decode_task_claim};
pub use request::{
    activate_task_start, cancel_task_request, complete_task_request, create_task_request,
    delete_task_start, get_task_dag_request, list_tasks_request, task_request, update_task_request,
};
pub use response::{
    DecodeGetTaskDagResponseError, activate_task_preflight, activate_task_result,
    cancel_task_response, complete_task_response, create_task_response,
    decode_get_task_dag_response, delete_task_preflight, delete_task_result, get_task_dag_response,
    list_tasks_response, update_task_response,
};
pub(crate) use response::{blocked_by_issue, blocked_by_status};
