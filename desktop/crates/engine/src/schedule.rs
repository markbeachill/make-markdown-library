//! Scheduled runs, through Windows Task Scheduler.

use crate::config::{Job, Schedule};
use crate::util;
use anyhow::{Context, Result, bail};

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn time(s: &str) -> Result<(u32, u32)> {
    let (h, m) = s.trim().split_once(':').context("Give the time as hours and minutes, such as 02:00.")?;
    match (h.parse(), m.parse()) {
        (Ok(h), Ok(m)) if h < 24 && m < 60 => Ok((h, m)),
        _ => bail!("\"{s}\" is not a valid time. Use the 24-hour clock, such as 02:00."),
    }
}

pub fn check(s: &Schedule) -> Result<()> {
    match s.mode.as_str() {
        "every" if !(5..=1439).contains(&s.every_minutes) => bail!("Choose between 5 minutes and 23 hours between runs."),
        "daily" | "weekly" => {
            time(&s.time)?;
            if s.mode == "weekly" && (s.days.is_empty() || s.days.iter().any(|d| !DAYS.contains(&d.as_str()))) {
                bail!("Choose at least one day of the week.");
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The task definition. A missed run starts when the PC is next on, a run never
/// overlaps itself, and laptops on battery are included.
pub fn task_xml(job: &Job, program: &str) -> Result<String> {
    check(&job.schedule)?;
    let s = &job.schedule;
    let trigger = match s.mode.as_str() {
        "every" => format!(
            "<TimeTrigger><Repetition><Interval>PT{}M</Interval></Repetition><StartBoundary>2026-01-01T00:00:00</StartBoundary><Enabled>true</Enabled></TimeTrigger>",
            s.every_minutes
        ),
        mode => {
            let (h, m) = time(&s.time)?;
            let when = if mode == "daily" {
                "<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>".to_string()
            } else {
                let days: String = DAYS.iter().filter(|d| s.days.iter().any(|x| x == *d)).map(|d| format!("<{d} />")).collect();
                format!("<ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek>{days}</DaysOfWeek></ScheduleByWeek>")
            };
            format!("<CalendarTrigger><StartBoundary>2026-01-01T{h:02}:{m:02}:00</StartBoundary><Enabled>true</Enabled>{when}</CalendarTrigger>")
        }
    };
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Runs the Markdown Library job "{name}".</Description></RegistrationInfo>
  <Triggers>{trigger}</Triggers>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{program}</Command><Arguments>--run-job {id}</Arguments></Exec></Actions>
</Task>
"#,
        name = xml(&job.name), program = xml(program), id = job.id
    ))
}

fn task_name(id: &str) -> String {
    format!("Markdown Library\\{id}")
}

fn schtasks(args: &[&str]) -> Result<()> {
    let mut c = std::process::Command::new("schtasks.exe");
    let out = util::quiet(c.args(args)).output().context("Windows Task Scheduler could not be reached")?;
    if !out.status.success() {
        bail!("Windows Task Scheduler refused: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Make Task Scheduler match the job. `program` is the app itself.
pub fn apply(job: &Job, program: &str) -> Result<()> {
    if !cfg!(windows) {
        if job.schedule.mode != "off" {
            bail!("Schedules need Windows.");
        }
        return Ok(());
    }
    if job.schedule.mode == "off" {
        return remove(&job.id);
    }
    let text = task_xml(job, program)?;
    let mut data = vec![0xFF, 0xFE];
    data.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let file = std::env::temp_dir().join(format!("mdlib-task-{}-{}.xml", job.id, std::process::id()));
    std::fs::write(&file, data)?;
    let result = schtasks(&["/Create", "/TN", &task_name(&job.id), "/XML", &file.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&file);
    result
}

pub fn exists(id: &str) -> bool {
    cfg!(windows) && schtasks(&["/Query", "/TN", &task_name(id)]).is_ok()
}

pub fn remove(id: &str) -> Result<()> {
    if exists(id) { schtasks(&["/Delete", "/TN", &task_name(id), "/F"]) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_definition_is_complete_and_valid() {
        let mut job = Job { id: "a-1".into(), name: "R&D <notes>".into(), ..Default::default() };
        job.schedule = Schedule { mode: "weekly".into(), time: "7:05".into(), days: vec!["Friday".into(), "Monday".into()], ..Default::default() };
        let x = task_xml(&job, r"C:\Program Files\M & L\app.exe").unwrap();
        let doc = roxmltree::Document::parse(&x).unwrap();
        let text = |n: &str| doc.descendants().find(|e| e.tag_name().name() == n).and_then(|e| e.text()).map(String::from);
        assert_eq!(text("StartBoundary").unwrap(), "2026-01-01T07:05:00");
        assert_eq!(text("Command").unwrap(), r"C:\Program Files\M & L\app.exe");
        assert_eq!(text("Arguments").unwrap(), "--run-job a-1");
        assert_eq!(text("StartWhenAvailable").unwrap(), "true");
        assert!(x.contains("<Monday /><Friday />"));
        job.schedule.time = "25:00".into();
        assert!(task_xml(&job, "x").is_err());
        job.schedule = Schedule { mode: "every".into(), every_minutes: 90, ..Default::default() };
        assert!(task_xml(&job, "x").unwrap().contains("PT90M"));
    }

    /// Uses the real Task Scheduler, and cleans up after itself.
    #[cfg(windows)]
    #[test]
    fn windows_accepts_the_task() {
        let mut job = Job { id: format!("test-{}", std::process::id()), name: "Test".into(), ..Default::default() };
        for mode in ["daily", "weekly", "every"] {
            job.schedule.mode = mode.into();
            apply(&job, r"C:\Windows\System32\cmd.exe").unwrap();
            assert!(exists(&job.id), "{mode}");
        }
        job.schedule.mode = "off".into();
        apply(&job, "").unwrap();
        assert!(!exists(&job.id));
    }
}
