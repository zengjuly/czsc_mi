//! P2-a：用户 crontab 定时任务管理（对齐 Python mystery/services/cron_manager.py，零额外外部依赖除 sha1）。
//! - job_id = 整行 UTF-8 SHA1 前 12 位（与 Python hashlib.sha1(line)[:12] 完全一致）。
//! - 启停以注释/取消注释方式，只改目标行，其余原样保留。
//! - env 行与纯注释行不暴露为任务条目（env 暴露但标记 kind=env）。
use sha1::{Digest, Sha1};
use std::process::Command;

/// 已知任务 → 友好名（按命令文本匹配，顺序即优先级，对齐 CRON_KNOWN）。
const CRON_KNOWN: &[(&str, &str)] = &[
    ("minute_macd_watch.sh", "分钟 MACD 盘中监控"),
    ("daily_feishu.sh", "收盘日报（飞书）"),
    ("daily_report.sh", "每日分析报告"),
    ("daily_pipeline.sh", "每日流水线"),
    ("daily_rebuild.sh", "收盘后重建当日日K(W185)"),
    ("valuation_sync.sh", "收盘后批量估值+股息率同步(W187)"),
    ("weekly_shares.sh", "每周自选股同步"),
    ("auto-sync", "行情库自动同步（marketdb）"),
];
const CZSC_MI_MARKERS: &[&str] = &[
    "czsc_mi", "minute_macd_watch.sh", "daily_feishu.sh", "daily_report.sh",
    "daily_pipeline.sh", "daily_rebuild.sh", "valuation_sync.sh",
    "weekly_shares.sh", "auto-sync",
];

#[derive(Debug, Clone, serde::Serialize)]
pub struct CronJob {
    pub job_id: String,
    pub line: String,
    pub schedule: String,
    pub command: String,
    pub label: String,
    pub enabled: bool,
    pub kind: String,
}

/// 整行 SHA1 前 12 位（与 Python hashlib.sha1(line.encode()).hexdigest()[:12] 一致）。
pub fn entry_id(line: &str) -> String {
    let mut h = Sha1::new();
    h.update(line.as_bytes());
    let digest = h.finalize();
    let hex: String = digest.iter().map(|b| format!("{:02x}", b)).collect();
    hex[..12].to_string()
}

fn label_of(command: &str) -> &str {
    for (marker, label) in CRON_KNOWN {
        if command.contains(marker) { return label; }
    }
    "自定义任务"
}

fn kind_of(command: &str, line: &str) -> String {
    if is_env_line(line) { return "env".to_string(); }
    if CZSC_MI_MARKERS.iter().any(|m| command.contains(m)) || line.contains("czsc_mi") {
        return "czsc_mi".to_string();
    }
    "other".to_string()
}

fn is_env_line(line: &str) -> bool {
    let b = line.as_bytes();
    if b.is_empty() || !(b[0].is_ascii_alphabetic() || b[0] == b'_') { return false; }
    let mut i = 1;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') { i += 1; }
    i < b.len() && b[i] == b'='
}

/// 计划表达式校验：5 段（仅数字/*/,-/）或 @reboot/@daily 等简写。
pub fn valid_schedule(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() { return false; }
    if s.starts_with('@') {
        return matches!(s, "@reboot" | "@yearly" | "@annually" | "@monthly"
            | "@weekly" | "@daily" | "@midnight" | "@hourly");
    }
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() != 5 { return false; }
    parts.iter().all(|p| !p.is_empty() && p.chars().all(|c|
        c.is_ascii_digit() || matches!(c, '*' | ',' | '-' | '/')))
}

/// 从计划表达式后切出命令（返回 (schedule, command)）。
fn split_sched_cmd(probe: &str) -> Option<(&str, &str)> {
    if probe.starts_with('@') {
        let mut it = probe.splitn(2, char::is_whitespace);
        let sch = it.next()?;
        let cmd = it.next()?.trim();
        if valid_schedule(sch) && !cmd.is_empty() { return Some((sch, cmd)); }
        return None;
    }
    let parts: Vec<&str> = probe.splitn(6, char::is_whitespace).collect();
    if parts.len() < 6 { return None; }
    let sch = &probe[..probe.len() - parts[5].len()].trim_end();
    let cmd = parts[5].trim();
    if valid_schedule(sch) { Some((sch, cmd)) } else { None }
}

/// 解析 crontab 文本为任务列表（无副作用）。
pub fn parse_crontab(content: &str) -> Vec<CronJob> {
    let mut jobs = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() { continue; }
        if is_env_line(line) {
            jobs.push(CronJob {
                job_id: entry_id(line), line: line.to_string(), schedule: String::new(),
                command: line.to_string(), label: "(env)".into(), enabled: true, kind: "env".into(),
            });
            continue;
        }
        let (disabled, probe) = if line.trim_start().starts_with('#') {
            let cand = line.trim_start()[1..].trim_start();
            if split_sched_cmd(cand).is_some() { (true, cand) } else { continue; }
        } else { (false, line) };
        if let Some((sch, cmd)) = split_sched_cmd(probe) {
            jobs.push(CronJob {
                job_id: entry_id(line), line: line.to_string(),
                schedule: sch.to_string(), command: cmd.to_string(),
                label: label_of(cmd).to_string(), enabled: !disabled,
                kind: kind_of(cmd, line).to_string(),
            });
        }
    }
    jobs
}

/// 读当前用户 crontab（无 crontab 视为空）。
pub fn crontab_list() -> Result<String, String> {
    let out = Command::new("crontab").arg("-l").output()
        .map_err(|e| format!("crontab 读取失败: {}", e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        if err.to_lowercase().contains("no crontab") { Ok(String::new()) }
        else { Err(format!("crontab 读取失败: {}", err.trim())) }
    }
}

/// 写 crontab（整体覆盖）。
fn crontab_write(content: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new("crontab").arg("-").stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .spawn().map_err(|e| format!("crontab 写入失败: {}", e))?;
    if let Some(stdin) = child.stdin.as_mut() {
        stdin.write_all(content.as_bytes()).map_err(|e| format!("crontab 写入失败: {}", e))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("crontab 写入失败: {}", e))?;
    if out.status.success() { Ok(()) }
    else { Err(format!("crontab 写入失败: {}", String::from_utf8_lossy(&out.stderr).trim())) }
}

fn rewrite(lines: &[String]) -> Result<(), String> {
    let mut s = lines.join("\n");
    if !lines.is_empty() { s.push('\n'); }
    crontab_write(&s)
}

/// 启停单条任务（注释/取消注释目标行），返回是否发生改动。
pub fn set_enabled(job_id: &str, enabled: bool) -> Result<bool, String> {
    let content = crontab_list()?;
    let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    for line in lines.iter_mut() {
        if line.trim().is_empty() || entry_id(line) != job_id { continue; }
        let stripped = line.trim_start();
        if enabled && stripped.starts_with('#') {
            *line = stripped[1..].trim_start().to_string();
            return rewrite(&lines).map(|_| true);
        } else if !enabled && !stripped.starts_with('#') {
            *line = format!("# {}", line);
            return rewrite(&lines).map(|_| true);
        }
    }
    Ok(false)
}

/// 追加一条任务；schedule 校验、command 禁换行。
pub fn add_job(schedule: &str, command: &str, comment: &str) -> Result<CronJob, String> {
    let schedule = schedule.trim();
    let command = command.trim();
    if schedule.is_empty() || command.is_empty() {
        return Err("schedule 与 command 均不能为空".into());
    }
    if !valid_schedule(schedule) {
        return Err("schedule 需为 5 段 cron 表达式或 @daily 等简写".into());
    }
    if command.contains('\n') || command.contains('\r') {
        return Err("command 不能包含换行".into());
    }
    let mut lines: Vec<String> = crontab_list()?.lines().map(|s| s.to_string()).collect();
    let new_line = format!("{} {}", schedule, command);
    if !comment.trim().is_empty() { lines.push(format!("# {}", comment.trim())); }
    lines.push(new_line.clone());
    rewrite(&lines)?;
    let kind = kind_of(command, &new_line);
    Ok(CronJob {
        job_id: entry_id(&new_line), line: new_line, schedule: schedule.to_string(),
        command: command.to_string(), label: label_of(command).to_string(),
        enabled: true, kind,
    })
}

/// 删除任务行（连同紧邻上一行的说明注释）。
pub fn remove_job(job_id: &str) -> Result<bool, String> {
    let content = crontab_list()?;
    let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    for i in 0..lines.len() {
        if lines[i].trim().is_empty() || entry_id(&lines[i]) != job_id { continue; }
        lines.remove(i);
        if i > 0 && lines[i - 1].trim_start().starts_with('#') { lines.remove(i - 1); }
        rewrite(&lines)?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_id_matches_python_sha1() {
        // 金标由 Python hashlib.sha1(line.encode()).hexdigest()[:12] 生成
        assert_eq!(entry_id("30 17 * * 1-5 /bin/bash -c 'marketdb auto-sync' >> log 2>&1"), "e303b1f2787a");
        assert_eq!(entry_id("# 1,31 9-15 * * 1-5 /bin/bash minute_macd_watch.sh >> log 2>&1"), "223e19c1c508");
        assert_eq!(entry_id("0 * * * * cd /home/ubuntu/stock/czsc_mi && czsc-mi mifav-sync"), "f7efc144a5e1");
        assert_eq!(entry_id("PATH=/home/ubuntu/stock/venv/bin:/usr/bin"), "88958f91421b");
        assert_eq!(entry_id("@reboot mkdir -p /home/ubuntu/stock/czsc_mi/logs"), "c7c9b72681d2");
    }

    #[test]
    fn parse_disabled_and_env() {
        let txt = "PATH=/usr/bin\n# 1,31 9-15 * * 1-5 /bin/bash minute_macd_watch.sh >> l 2>&1\n# 纯注释\n@reboot mkdir -p x\n";
        let jobs = parse_crontab(txt);
        assert_eq!(jobs.len(), 3); // env + disabled任务 + @reboot；纯注释跳过
        assert_eq!(jobs[0].kind, "env");
        assert!(!jobs[1].enabled);
        assert_eq!(jobs[1].label, "分钟 MACD 盘中监控");
        assert_eq!(jobs[1].kind, "czsc_mi");
        assert!(jobs[2].enabled);
    }

    #[test]
    fn schedule_validation() {
        assert!(valid_schedule("30 17 * * 1-5"));
        assert!(valid_schedule("@reboot"));
        assert!(valid_schedule("1,31 9-15 * * 1-5"));
        assert!(!valid_schedule(""));
        assert!(!valid_schedule("* * *"));
        assert!(!valid_schedule("60 * * * * foo"));
        assert!(!valid_schedule("@yearlyx"));
    }
}
