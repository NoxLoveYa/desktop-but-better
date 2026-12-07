//! The Task Scheduler task definition (pure text).

use crate::names::{is_sid_text, TASK_NAME};

/// `text` for XML element content.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The task: for `sid` only, interactive logon only (it never runs with a stored password or when nobody is signed in),
/// highest privileges, no trigger (dbb-shell starts it), one instance, no time limit, and it runs `exe --serve`. `None`
/// for a SID that is not one.
pub fn task_xml(sid: &str, exe: &str) -> Option<String> {
    if !is_sid_text(sid) || exe.is_empty() || exe.chars().any(char::is_control) {
        return None;
    }
    let (sid, exe) = (escape(sid), escape(exe));
    Some(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>{description} Started by dbb-shell on demand; it only brings windows of administrator programs to the front, minimises and restores them.</Description>
  </RegistrationInfo>
  <Triggers />
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--serve</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        description = TASK_NAME
    ))
}
