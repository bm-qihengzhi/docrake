use serde::Serialize;
use serde_json::json;
use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const VERSION: &str = "0.1.0";

/// 统一的 JSON 信封：所有命令、成功失败都恰好向 stdout 写一个对象。
#[derive(Debug, Serialize)]
pub struct Envelope<T: Serialize> {
    pub ok: bool,
    pub command: String,
    pub version: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
}

#[derive(Debug, Serialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
}

/// 输出成功信封并刷新 stdout。
pub fn emit_json<T: Serialize>(command: &str, data: &T) {
    let env = Envelope {
        ok: true,
        command: command.to_string(),
        version: VERSION,
        data: Some(data),
        error: None,
    };
    println!("{}", serde_json::to_string(&env).unwrap());
    let _ = std::io::stdout().flush();
}

/// 输出失败信封并刷新 stdout。
pub fn emit_error(command: &str, code: &str, message: &str) {
    let env = Envelope::<serde_json::Value> {
        ok: false,
        command: command.to_string(),
        version: VERSION,
        data: None,
        error: Some(ErrorInfo {
            code: code.to_string(),
            message: message.to_string(),
        }),
    };
    println!("{}", serde_json::to_string(&env).unwrap());
    let _ = std::io::stdout().flush();
}

/// 构造一个失败信封的 JSON 值（供测试/组装）。
pub fn error_json(command: &str, code: &str, message: &str) -> serde_json::Value {
    json!({
        "ok": false,
        "command": command,
        "version": VERSION,
        "error": { "code": code, "message": message }
    })
}

/// stderr 日志：级别 + 时间戳 + 消息。stdout 永远不碰。
pub fn log(level: &str, msg: &str) {
    let ts = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    eprintln!("[{}] {} {}", level, ts, msg);
}

/// 索引进度上报器（只写 stderr，stdout 契约完全不受影响）。
///
/// - TTY：用 `\r` 原地刷新
/// - 非 TTY / 脚本：每行一条，可被读取
/// - `--json`：stderr 输出结构化 JSON 行 `{"event":"progress",...}`
/// - `-q`：静默
#[derive(Clone)]
pub struct ProgressReporter {
    as_json: bool,
    quiet: bool,
    tty: bool,
    last_emit: Arc<Mutex<Instant>>,
    interval_ms: u128,
}

impl ProgressReporter {
    pub fn new(as_json: bool, quiet: bool) -> Self {
        Self {
            as_json,
            quiet,
            tty: std::io::stderr().is_terminal(),
            last_emit: Arc::new(Mutex::new(Instant::now())),
            interval_ms: 500,
        }
    }

    /// 不带节流的一次性进度消息（如扫描阶段完成）。
    pub fn milestone(&self, phase: &str, done: usize, total: usize, elapsed_ms: f64) {
        if self.quiet {
            return;
        }
        if self.as_json {
            eprintln!(
                "{}",
                json!({
                    "event": "progress",
                    "phase": phase,
                    "done": done,
                    "total": total,
                    "elapsed_ms": (elapsed_ms * 10.0).round() / 10.0
                })
            );
        } else {
            let label = match phase {
                "scan" => "扫描",
                "todo" => "待处理",
                other => other,
            };
            eprintln!("[{}] {}/{}  ({:.1}s)", label, done, total, elapsed_ms / 1000.0);
        }
        let _ = std::io::stderr().flush();
    }

    /// 节流上报处理进度，避免刷屏。
    pub fn tick(&self, done: usize, total: usize, failed: usize, elapsed_ms: f64) {
        if self.quiet {
            return;
        }
        let now = Instant::now();
        {
            let mut last = self.last_emit.lock().unwrap();
            if now.duration_since(*last).as_millis() < self.interval_ms && done < total {
                return;
            }
            *last = now;
        }
        let pct = if total > 0 {
            (done as f64 / total as f64 * 100.0).min(100.0)
        } else {
            100.0
        };
        let rate = if elapsed_ms > 0.0 {
            done as f64 / (elapsed_ms / 1000.0)
        } else {
            0.0
        };
        if self.as_json {
            eprintln!(
                "{}",
                json!({
                    "event": "progress",
                    "phase": "index",
                    "done": done,
                    "total": total,
                    "pct": (pct * 10.0).round() / 10.0,
                    "failed": failed,
                    "rate": (rate * 10.0).round() / 10.0,
                    "elapsed_ms": (elapsed_ms * 10.0).round() / 10.0
                })
            );
        } else if self.tty {
            eprint!(
                "\r索引 {}/{} ({:.1}%) 失败 {} | {:.0} 文件/秒",
                done, total, pct, failed, rate
            );
        } else {
            eprintln!(
                "索引 {}/{} ({:.1}%) 失败 {} | {:.0} 文件/秒",
                done, total, pct, failed, rate
            );
        }
        let _ = std::io::stderr().flush();
    }

    /// 进度结束，TTY 下补换行，避免后续汇总覆盖同一行。
    pub fn finish(&self) {
        if self.quiet || !self.tty || self.as_json {
            return;
        }
        eprintln!();
        let _ = std::io::stderr().flush();
    }
}

/// 退出码常量。
pub mod exit {
    pub const OK: i32 = 0;
    pub const NO_HITS: i32 = 1;
    pub const ERROR: i32 = 2;
    pub const INTERRUPTED: i32 = 130;
}
