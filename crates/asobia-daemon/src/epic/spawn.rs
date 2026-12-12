//! How the daemon starts legendary: the platform's tool process, in a Windows job with
//! the limits of the command (`asobia_legendary::command::Profile`).

use std::time::Duration;

use asobia_legendary::{Call, Child, Spawned, Spawner};
use asobia_platform::processes::{ToolLimits, ToolProcess, ToolSpec};

/// See the module docs.
pub struct PlatformSpawner;

struct ProcessChild(ToolProcess);

impl Child for ProcessChild {
    fn wait_timeout(&mut self, within: Duration) -> Option<i32> {
        self.0.wait_timeout(within)
    }

    fn kill(&mut self) {
        self.0.kill();
    }
}

impl Spawner for PlatformSpawner {
    fn spawn(&self, call: &Call) -> std::io::Result<Spawned> {
        let spec = ToolSpec {
            program: call.program.clone(),
            args: call.args.clone(),
            env: call.env.clone(),
            current_dir: call.current_dir.clone(),
            limits: ToolLimits {
                processes: call.processes,
                memory: call.memory,
            },
        };
        // The error's text holds no path (`ProcessError`).
        let (process, outputs) = ToolProcess::spawn(&spec).map_err(std::io::Error::other)?;
        Ok(Spawned {
            child: Box::new(ProcessChild(process)),
            stdout: outputs.stdout,
            stderr: outputs.stderr,
        })
    }
}
