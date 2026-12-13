use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use testcontainers::core::logs::LogFrame;

#[derive(Clone, Default)]
pub(crate) struct ContainerLogs(Arc<Mutex<VecDeque<String>>>);

impl ContainerLogs {
    pub(crate) fn consumer(&self) -> impl Fn(&LogFrame) + Send + Sync + 'static {
        let logs = self.clone();
        move |frame| {
            let mut tail = logs.0.lock().expect("container log buffer poisoned");
            if tail.len() == 64 {
                tail.pop_front();
            }
            tail.push_back(String::from_utf8_lossy(frame.bytes()).into_owned());
        }
    }

    pub(crate) fn report_on_error<T, E>(&self, result: Result<T, E>) -> Result<T, E> {
        if result.is_err() {
            eprintln!("Last container logs before startup failed:");
            for frame in self.0.lock().expect("container log buffer poisoned").iter() {
                eprint!("{frame}");
            }
        }
        result
    }
}
