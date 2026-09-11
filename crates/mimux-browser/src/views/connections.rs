pub(crate) mod authentication_gate;
pub(crate) mod connections_view;
mod pairing_code;

fn connection_error_message(error: &tonic::Status) -> String {
    match error.code() {
        tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Unknown => {
            "Could not connect to the computer. Check its network connection and try again."
                .to_owned()
        }
        _ => error.message().to_owned(),
    }
}
