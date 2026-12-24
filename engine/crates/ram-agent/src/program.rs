//! `run_program`: a small JavaScript program that calls MCP tools (ADR 0070).
//!
//! Called one by one, each answer goes through the model, also the parts it
//! only hands on to the next call. In a program the answers stay here, and the
//! model reads what the program prints. The engine is QuickJS: no files, no
//! network, no modules. All it can do is call [`Ask`], and every ask takes the
//! same road as a direct call: hooks, policy, approval.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use std::time::Instant;

use rquickjs::CatchResultExt;
use rquickjs::Context;
use rquickjs::Function;
use rquickjs::Runtime;
use serde_json::Value;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use crate::model::ToolSchema;

pub const PROGRAM_TOOL: &str = "run_program";

/// Tool calls one program may make.
pub const MAX_CALLS: u32 = 200;

/// Memory the program may take.
const MEMORY: usize = 128 << 20;

/// How long it may compute between two calls. The calls have their own limits.
const COMPUTE: Duration = Duration::from_secs(20);

/// Printed text that is kept.
const MAX_PRINTED: usize = 1 << 20;

/// One tool call the program makes, and where its answer goes.
pub struct Ask {
    pub name: String,
    pub arguments: String,
    pub answer: oneshot::Sender<Result<String, String>>,
}

pub fn schema() -> ToolSchema {
    ToolSchema {
        name: PROGRAM_TOOL.to_string(),
        description: "Run a short JavaScript program that calls MCP tools (names that start with \
`mcp__`). Use it when calls feed each other, repeat over a list, or return far more than you need. \
`tool(name, arguments)` returns the answer, parsed when it is JSON, and throws when the call fails. \
You read only what the program prints with `print(...)` or returns. It has no files, network or imports."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "code": { "type": "string", "description": "The body of the program." },
                "description": { "type": "string", "description": "What it does, in a few words." }
            },
            "required": ["code"],
            "additionalProperties": false
        }),
    }
}

const PRELUDE: &str = r#"
globalThis.print = (...items) => __print(items.map(item =>
    typeof item === 'string' ? item : item instanceof Error ? String(item) : JSON.stringify(item) ?? String(item)).join(' '));
globalThis.console = { log: print, info: print, warn: print, error: print };
globalThis.tool = (name, input) => {
    const answer = JSON.parse(__call(String(name), JSON.stringify(input ?? {})));
    if (answer.error !== undefined) throw new Error(answer.error);
    try { return JSON.parse(answer.text); } catch { return answer.text; }
};
"#;

/// Runs `code` on this thread until it ends. `Ok` is what it printed, `Err`
/// the same with the reason it stopped.
pub fn run(
    code: &str,
    asks: mpsc::Sender<Ask>,
    cancelled: impl Fn() -> bool + Send + 'static,
) -> Result<String, String> {
    let printed = Rc::new(RefCell::new(String::new()));
    let ended = attempt(code, asks, cancelled, &printed);
    let printed = printed.take();
    match ended {
        Ok(()) if printed.is_empty() => Ok("The program ended and printed nothing.".to_string()),
        Ok(()) => Ok(printed),
        Err(reason) if printed.is_empty() => Err(reason),
        Err(reason) => Err(format!("{printed}{reason}")),
    }
}

fn attempt(
    code: &str,
    asks: mpsc::Sender<Ask>,
    cancelled: impl Fn() -> bool + Send + 'static,
    printed: &Rc<RefCell<String>>,
) -> Result<(), String> {
    let engine = |error: rquickjs::Error| format!("The program could not run: {error}");
    let runtime = Runtime::new().map_err(engine)?;
    runtime.set_memory_limit(MEMORY);
    let since = Rc::new(Cell::new(Instant::now()));
    let clock = Rc::clone(&since);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        cancelled() || clock.get().elapsed() > COMPUTE
    })));
    let context = Context::full(&runtime).map_err(engine)?;
    let failed: Rc<RefCell<Option<String>>> = Rc::default();
    let settled = Rc::new(Cell::new(false));
    context.with(|cx| -> Result<(), String> {
        let globals = cx.globals();
        let clock = Rc::clone(&since);
        let call = move |name: String, arguments: String| -> String {
            let answer = ask(&asks, name, arguments);
            // Waiting for a tool, or for a person's yes, is not computing.
            clock.set(Instant::now());
            match answer {
                Ok(text) => json!({ "text": text }),
                Err(error) => json!({ "error": error }),
            }
            .to_string()
        };
        let out = Rc::clone(printed);
        let print = move |line: String| {
            let mut out = out.borrow_mut();
            if out.len() < MAX_PRINTED {
                out.push_str(&line);
                out.push('\n');
            }
        };
        let (done, broken) = (Rc::clone(&settled), Rc::clone(&failed));
        let end = move |error: Option<String>| {
            done.set(true);
            *broken.borrow_mut() = error;
        };
        globals
            .set("__call", Function::new(cx.clone(), call))
            .and_then(|()| globals.set("__print", Function::new(cx.clone(), print)))
            .and_then(|()| globals.set("__end", Function::new(cx.clone(), end)))
            .and_then(|()| cx.eval::<(), _>(PRELUDE))
            .map_err(engine)?;
        let whole = format!(
            "(async () => {{\n{code}\n}})().then(value => {{ if (value !== undefined) print(value); __end(null); }}, error => __end(String(error) + (error?.stack ? '\\n' + error.stack : '')))"
        );
        cx.eval::<(), _>(whole)
            .catch(&cx)
            .map_err(|error| format!("The program did not start: {error}"))
    })?;
    // What an `await` left to do; a failure there ends in `__end` as well.
    context.with(|cx| {
        let _ = cx.drain_jobs();
    });
    if let Some(error) = failed.take() {
        // Its frames count one line more than the program has.
        return Err(format!("The program failed: {}", error.trim_end()));
    }
    if settled.get() {
        return Ok(());
    }
    Err(match since.get().elapsed() > COMPUTE {
        true => format!(
            "The program was stopped: it computed for {} s without calling a tool.",
            COMPUTE.as_secs()
        ),
        false => "The program was stopped, or waits for something that never comes.".to_string(),
    })
}

fn ask(asks: &mpsc::Sender<Ask>, name: String, arguments: String) -> Result<String, String> {
    let (answer, answered) = oneshot::channel();
    let gone = |_| "the turn has ended".to_string();
    asks.blocking_send(Ask {
        name,
        arguments,
        answer,
    })
    .map_err(|_| "the turn has ended".to_string())?;
    answered.blocking_recv().map_err(gone)?
}

/// The program in a call's arguments.
pub fn code(arguments: &Value) -> Option<String> {
    arguments
        .get("code")
        .and_then(Value::as_str)
        .filter(|code| !code.trim().is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `code` with a tool that doubles `n`, names itself, or fails.
    fn program(code: &str) -> Result<String, String> {
        let (asks, mut asked) = mpsc::channel::<Ask>(1);
        let code = code.to_string();
        let running = std::thread::spawn(move || run(&code, asks, || false));
        while let Some(ask) = asked.blocking_recv() {
            let input: Value = serde_json::from_str(&ask.arguments).expect("arguments");
            let answer = match ask.name.as_str() {
                "double" => Ok(json!({ "n": input["n"].as_i64().unwrap_or(0) * 2 }).to_string()),
                "say" => Ok("plain words".to_string()),
                other => Err(format!("unknown tool {other}")),
            };
            let _ = ask.answer.send(answer);
        }
        running.join().expect("the program's thread")
    }

    #[test]
    fn calls_feed_each_other_and_only_the_end_is_shown() {
        assert_eq!(
            program(
                "let n = 1;\nfor (let i = 0; i < 5; i++) n = tool('double', { n }).n;\nreturn { n };"
            ),
            Ok("{\"n\":32}\n".to_string())
        );
        assert_eq!(
            program("print(await tool('say'), 2); console.log([1])"),
            Ok("plain words 2\n[1]\n".to_string())
        );
        assert_eq!(
            program(
                "const all = await Promise.all([1, 2].map(async n => (await tool('double', { n })).n)); return all"
            ),
            Ok("[2,4]\n".to_string())
        );
    }

    #[test]
    fn a_failure_says_why_and_keeps_what_was_printed() {
        let failed = program("print('one'); tool('nope')").expect_err("fails");
        assert!(failed.starts_with("one\nThe program failed: "), "{failed}");
        assert!(failed.contains("unknown tool nope"), "{failed}");
        assert_eq!(
            program("try { tool('nope') } catch (e) { return 'caught' }"),
            Ok("caught\n".to_string())
        );
        let broken = program("let = ;").expect_err("does not parse");
        assert!(broken.contains("did not start"), "{broken}");
        let waits = program("await new Promise(() => {})").expect_err("never ends");
        assert!(waits.contains("never comes"), "{waits}");
    }

    #[test]
    fn there_is_nothing_but_tools_and_a_loop_ends() {
        assert_eq!(
            program("return [typeof require, typeof fetch, typeof process, typeof std].join()"),
            Ok("undefined,undefined,undefined,undefined\n".to_string())
        );
        let (asks, _asked) = mpsc::channel::<Ask>(1);
        let started = Instant::now();
        let ended = run("while (true) {}", asks, move || {
            started.elapsed() > Duration::from_millis(200)
        });
        assert!(ended.is_err(), "{ended:?}");
    }
}
