/// Drop network access for this process.
///
/// Linux: enter a new user and network namespace so the process has no
/// routes. Other systems: this binary does not link a socket stack; the
/// Windows firewall script blocks the executable as well.
pub fn seal_network() -> String {
    #[cfg(target_os = "linux")]
    {
        match seal_linux() {
            Ok(()) => "sealed".into(),
            Err(reason) => format!("unsealed:{reason}"),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        "unsealed:no-socket-api-linked".into()
    }
}

#[cfg(target_os = "linux")]
fn seal_linux() -> Result<(), String> {
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    // User namespace first. If this fails, the process is unchanged.
    let user = unsafe { libc::unshare(libc::CLONE_NEWUSER) };
    if user != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    std::fs::write("/proc/self/setgroups", "deny").map_err(|err| format!("setgroups: {err}"))?;
    std::fs::write("/proc/self/uid_map", format!("0 {uid} 1\n"))
        .map_err(|err| format!("uid_map: {err}"))?;
    std::fs::write("/proc/self/gid_map", format!("0 {gid} 1\n"))
        .map_err(|err| format!("gid_map: {err}"))?;
    // Network namespace only after the maps exist, so open files keep working.
    let net = unsafe { libc::unshare(libc::CLONE_NEWNET) };
    if net != 0 {
        return Err(format!("network: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}
