//! The `` !`command` `` shell commands of a slash command, handed from the
//! server (which expands the command) to the session's loop (which runs
//! them as its own shell calls at the start of the turn).

use std::collections::VecDeque;
use std::sync::Mutex;

/// One expanded command's shell commands, waiting for its turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The prompt the turn will have: the job belongs to that turn.
    pub prompt: String,
    pub commands: Vec<String>,
    /// The slash command's name and source, as PreSkillShellCommand hooks
    /// are told them.
    pub command_name: String,
    pub command_source: String,
}

/// The queue between the server and one session's loop.
#[derive(Debug, Default)]
pub struct PromptShell {
    jobs: Mutex<VecDeque<Job>>,
}

impl PromptShell {
    pub fn push(&self, job: Job) {
        self.lock().push_back(job);
    }

    /// The job for a turn with this prompt, if one is waiting.
    pub fn take(&self, prompt: &str) -> Option<Job> {
        let mut jobs = self.lock();
        let at = jobs.iter().position(|job| job.prompt == prompt)?;
        jobs.remove(at)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Job>> {
        self.jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
