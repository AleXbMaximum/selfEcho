//! Whether Windows Firewall lets other devices connect to selfEcho, and the rule that lets them.
//!
//! Where a network profile does not notify, Windows blocks a program that listens and asks no
//! one. The installer adds selfEcho's rule (`windows/hooks.nsh`); `state` reads whether connections
//! get through, and `allow` adds the rule again. The firewall is read through its COM interfaces:
//! netsh words its output in the user's language, and `Get-NetFirewallRule` can take minutes.

/// Whether other devices can connect to selfEcho through Windows Firewall.
#[cfg_attr(not(windows), allow(dead_code))] // a Mac build is never blocked
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Firewall {
    Open,
    /// `text` tells the user why, and what to do about it.
    Blocked {
        fix: Fix,
        text: String,
    },
}

/// What lets the connections through.
#[cfg_attr(not(windows), allow(dead_code))] // a Mac build is never blocked
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Fix {
    /// `allow`, once the user agrees to Windows' prompt.
    Allow,
    /// The network is public, which selfEcho's rule does not cover: the user makes it private.
    MakePrivate,
    /// Windows Security blocks every incoming connection, allowed apps' too, until the user turns
    /// that off; a rule changes nothing.
    AllowIncoming,
    /// Only a domain network is connected, which the rule does not cover either.
    AskAdministrator,
}

/// Reads the firewall and the networks this PC is on. Blocks, so call it off the main thread.
pub fn state() -> Result<Firewall, String> {
    imp::state()
}

/// Deletes every inbound rule for this program and adds selfEcho's, as the installer does, after
/// Windows asks the user for permission. Blocks until the user answers and netsh is done, so call
/// it off the main thread, then read `state` again: on a public network the rule does not apply.
pub fn allow() -> Result<(), String> {
    imp::allow()
}

// The firewall's profiles, NET_FW_PROFILE2_* in the Windows SDK.
#[cfg(any(windows, test))]
const DOMAIN: i32 = 1;
#[cfg(any(windows, test))]
const PRIVATE: i32 = 2;
#[cfg(any(windows, test))]
const PUBLIC: i32 = 4;

/// The settings of the profile of a connected network.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy)]
struct Profile {
    bit: i32,
    enabled: bool,
    /// "Blocks all incoming connections, including those in the list of allowed apps."
    block_all: bool,
    allow_by_default: bool,
}

/// The profiles on which enabled inbound rules for this program allow or block TCP.
#[cfg(any(windows, test))]
#[derive(Debug, Default, Clone, Copy)]
struct Rules {
    allow: i32,
    block: i32,
}

#[cfg(any(windows, test))]
fn judge(connected: &[Profile], rules: Rules) -> Firewall {
    // A block rule wins over an allow rule, and a profile that is off applies neither.
    let open = |profile: &Profile| {
        !profile.enabled
            || (!profile.block_all
                && rules.block & profile.bit == 0
                && (rules.allow & profile.bit != 0 || profile.allow_by_default))
    };
    // Other devices reach this PC on whichever network they share with it. With none connected
    // the firewall has nothing to block.
    if connected.is_empty() || connected.iter().any(open) {
        return Firewall::Open;
    }
    let (fix, text) = match connected.iter().find(|profile| profile.bit == PRIVATE) {
        Some(private) if private.block_all => (
            Fix::AllowIncoming,
            "Windows Firewall blocks all incoming connections on this network, even to allowed \
             apps, so other devices cannot connect to selfEcho. To change this, open Windows \
             Security, then Firewall & network protection, then Private network, and turn off \
             \"Blocks all incoming connections\".",
        ),
        Some(_) => (
            Fix::Allow,
            "Windows Firewall blocks other devices from connecting to selfEcho, so they cannot pair \
             with this PC or get files from it. Allow selfEcho through the firewall to fix this; \
             Windows asks for your permission first.",
        ),
        None if connected.iter().any(|profile| profile.bit == PUBLIC) => (
            Fix::MakePrivate,
            "This PC is on a public network, where Windows Firewall keeps other devices from \
             connecting to selfEcho. If you trust this network, make it private: in Settings, open \
             Network & internet, then this network's properties, and set its network profile type \
             to Private network.",
        ),
        None => (
            Fix::AskAdministrator,
            "This PC is on a domain network, where selfEcho's firewall rule does not apply, so \
             other devices cannot connect to selfEcho. Whoever manages the network can allow it.",
        ),
    };
    Firewall::Blocked { fix, text: text.to_owned() }
}

#[cfg(windows)]
mod imp {
    use super::{judge, Firewall, Profile, Rules, DOMAIN, PRIVATE, PUBLIC};
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use windows::core::Interface;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::NetworkManagement::WindowsFirewall::{
        INetFwPolicy2, INetFwRule, NetFwPolicy2, NET_FW_ACTION, NET_FW_ACTION_ALLOW,
        NET_FW_ACTION_BLOCK, NET_FW_IP_PROTOCOL_ANY, NET_FW_IP_PROTOCOL_TCP, NET_FW_PROFILE_TYPE2,
        NET_FW_RULE_DIR_IN,
    };
    use windows::Win32::Networking::NetworkListManager::{
        INetworkListManager, NetworkListManager, NLM_ENUM_NETWORK_CONNECTED,
        NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED, NLM_NETWORK_CATEGORY_PRIVATE,
        NLM_NETWORK_CATEGORY_PUBLIC,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::System::Ole::IEnumVARIANT;
    use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_DISPATCH};

    pub fn state() -> Result<Firewall, String> {
        let program = this_program()?;
        let _com = Com::start()?;
        let policy: INetFwPolicy2 =
            read(unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) })?;
        let bits = connected_profiles()?;
        let mut connected = Vec::new();
        for bit in [DOMAIN, PRIVATE, PUBLIC].into_iter().filter(|bit| bits & bit != 0) {
            let profile = NET_FW_PROFILE_TYPE2(bit);
            connected.push(Profile {
                bit,
                enabled: read(unsafe { policy.get_FirewallEnabled(profile) })?.as_bool(),
                block_all: read(unsafe { policy.get_BlockAllInboundTraffic(profile) })?.as_bool(),
                allow_by_default: read(unsafe { policy.get_DefaultInboundAction(profile) })?
                    == NET_FW_ACTION_ALLOW,
            });
        }
        Ok(judge(&connected, rules_for(&policy, &program)?))
    }

    /// The profiles of the networks this PC is connected to, as Settings shows them. Not the
    /// firewall's `CurrentProfileTypes`: that also counts adapters with no network, such as WSL's
    /// virtual one, as public, so a PC whose only network is private has the public profile too.
    fn connected_profiles() -> Result<i32, String> {
        let manager: INetworkListManager =
            read(unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) })?;
        let networks = read(unsafe { manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED) })?;
        let mut bits = 0;
        loop {
            let mut next = [None];
            read(unsafe { networks.Next(&mut next, None) })?;
            let [Some(network)] = next else {
                return Ok(bits);
            };
            bits |= match read(unsafe { network.GetCategory() })? {
                NLM_NETWORK_CATEGORY_PUBLIC => PUBLIC,
                NLM_NETWORK_CATEGORY_PRIVATE => PRIVATE,
                NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => DOMAIN,
                other => {
                    return Err(format!(
                        "Windows reported a kind of network selfEcho does not know: {}.",
                        other.0
                    ))
                }
            };
        }
    }

    fn rules_for(policy: &INetFwPolicy2, program: &Path) -> Result<Rules, String> {
        let program: Vec<u16> = program.as_os_str().encode_wide().collect();
        let listed = read(unsafe { policy.Rules() })?;
        let all: IEnumVARIANT = read(unsafe { listed._NewEnum() }.and_then(|all| all.cast()))?;
        let mut rules = Rules::default();
        loop {
            let mut item = Item(VARIANT::default());
            let mut fetched = 0;
            read(unsafe { all.Next(std::slice::from_mut(&mut item.0), &mut fetched) }.ok())?;
            if fetched == 0 {
                return Ok(rules);
            }
            match read(inbound_tcp(&item.rule()?, &program))? {
                None => {}
                Some((NET_FW_ACTION_ALLOW, profiles)) => rules.allow |= profiles,
                Some((NET_FW_ACTION_BLOCK, profiles)) => rules.block |= profiles,
                Some((action, _)) => {
                    return Err(format!(
                        "Windows Firewall has a rule for selfEcho with an action selfEcho does not \
                         know: {}.",
                        action.0
                    ))
                }
            }
        }
    }

    /// The action and profiles of `rule` when it is an enabled inbound rule for `program` that
    /// covers TCP.
    fn inbound_tcp(
        rule: &INetFwRule,
        program: &[u16],
    ) -> windows::core::Result<Option<(NET_FW_ACTION, i32)>> {
        unsafe {
            if rule.Direction()? != NET_FW_RULE_DIR_IN || !rule.Enabled()?.as_bool() {
                return Ok(None);
            }
            let protocol = rule.Protocol()?;
            if protocol != NET_FW_IP_PROTOCOL_TCP.0 && protocol != NET_FW_IP_PROTOCOL_ANY.0 {
                return Ok(None);
            }
            if !same_path(&rule.ApplicationName()?, program) {
                return Ok(None);
            }
            Ok(Some((rule.Action()?, rule.Profiles()?)))
        }
    }

    /// Ordinal and ignoring case, as Windows compares file names.
    fn same_path(name: &[u16], program: &[u16]) -> bool {
        use windows_sys::Win32::Foundation::TRUE;
        use windows_sys::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
        name.len() == program.len()
            && unsafe {
                CompareStringOrdinal(
                    name.as_ptr(),
                    name.len() as i32,
                    program.as_ptr(),
                    program.len() as i32,
                    TRUE,
                )
            } == CSTR_EQUAL
    }

    /// One entry of the rule enumerator, cleared when dropped.
    struct Item(VARIANT);

    impl Item {
        fn rule(&self) -> Result<INetFwRule, String> {
            let unreadable = || "Windows Firewall listed a rule selfEcho cannot read.".to_owned();
            // SAFETY: `vt` names the member of the union that is set.
            let fields = unsafe { &self.0.Anonymous.Anonymous };
            if fields.vt != VT_DISPATCH {
                return Err(unreadable());
            }
            let dispatch = unsafe { fields.Anonymous.pdispVal.as_ref() }.ok_or_else(unreadable)?;
            read(dispatch.cast())
        }
    }

    impl Drop for Item {
        fn drop(&mut self) {
            if let Err(error) = unsafe { VariantClear(&mut self.0) } {
                log::error!("Could not release a firewall rule selfEcho read: {error}");
            }
        }
    }

    fn read<T>(result: windows::core::Result<T>) -> Result<T, String> {
        result.map_err(|e| format!("Could not read Windows Firewall's settings: {e}"))
    }

    pub fn allow() -> Result<(), String> {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcessId, GetExitCodeProcess, WaitForSingleObject, INFINITE,
        };
        use windows_sys::Win32::UI::Shell::{
            ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
            SHELLEXECUTEINFOW,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, SW_HIDE,
        };

        let program = this_program()?;
        let program = text(&program)?;
        // cmd.exe expands %NAME% even within quotes, and nothing escapes it there.
        if program.contains('%') {
            return Err(format!(
                "selfEcho cannot add its firewall rule: the path of its program, {program}, \
                 contains a %, which Windows would read as part of a variable."
            ));
        }
        let system = system_folder()?;
        let parameters = commands(text(&system.join("netsh.exe"))?, program);
        let (verb, file, parameters) =
            (wide("runas"), wide(system.join("cmd.exe")), wide(parameters));

        let _com = Com::start()?;
        // Windows brings the prompt to the front for a window of the asking process that is in
        // front; without one, the prompt may wait as a button flashing on the taskbar.
        let window = unsafe { GetForegroundWindow() };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        let ours = owner == unsafe { GetCurrentProcessId() };
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            hwnd: if ours { window } else { std::ptr::null_mut() },
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: parameters.as_ptr(),
            nShow: SW_HIDE,
            ..Default::default()
        };
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                return Err("selfEcho was not allowed through Windows Firewall, because the \
                            request for permission was declined."
                    .into());
            }
            return Err(format!("Could not ask Windows to change the firewall: {error}"));
        }
        if info.hProcess.is_null() {
            return Err("Windows started nothing to change the firewall.".into());
        }
        let mut code = 0;
        let ended = unsafe {
            WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
                && GetExitCodeProcess(info.hProcess, &mut code) != 0
        };
        let error = std::io::Error::last_os_error();
        if unsafe { CloseHandle(info.hProcess) } == 0 {
            log::error!("Could not close netsh's process: {}", std::io::Error::last_os_error());
        }
        if !ended {
            return Err(format!(
                "Could not learn whether Windows Firewall took selfEcho's rule: {error}"
            ));
        }
        if code != 0 {
            return Err(format!(
                "Windows Firewall did not take selfEcho's rule: netsh ended with code {code}."
            ));
        }
        Ok(())
    }

    /// The installer runs the same (`windows/hooks.nsh`): every inbound rule for the program goes,
    /// a stale block rule among them, and one rule then allows TCP from the local subnet on
    /// private networks. One elevated cmd runs both, so the user is asked once. /d skips AutoRun
    /// commands, /v:off keeps a ! literal, and /s strips only the outer quotes. The delete fails
    /// when no rule matches, so `&` joins the two, and cmd ends with the add's code.
    fn commands(netsh: &str, program: &str) -> String {
        format!(
            "/d /v:off /s /c \"\"{netsh}\" advfirewall firewall delete rule name=all dir=in \
             program=\"{program}\" & \"{netsh}\" advfirewall firewall add rule name=selfEcho \
             dir=in action=allow program=\"{program}\" protocol=TCP profile=private \
             remoteip=localsubnet enable=yes\""
        )
    }

    fn this_program() -> Result<PathBuf, String> {
        std::env::current_exe()
            .map_err(|e| format!("Could not find selfEcho's own program file: {e}"))
    }

    /// Where cmd.exe and netsh.exe are run from by full path, so that no file of the same name in
    /// another folder runs with the elevated rights.
    fn system_folder() -> Result<PathBuf, String> {
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let failed = || {
            format!("Could not find the Windows system folder: {}", std::io::Error::last_os_error())
        };
        // Asked with no buffer, it gives the length it needs, its terminator included.
        let length = unsafe { GetSystemDirectoryW(std::ptr::null_mut(), 0) };
        if length == 0 {
            return Err(failed());
        }
        let mut buffer = vec![0u16; length as usize];
        let written = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), length) };
        if written == 0 || written >= length {
            return Err(failed());
        }
        buffer.truncate(written as usize);
        Ok(PathBuf::from(OsString::from_wide(&buffer)))
    }

    fn text(path: &Path) -> Result<&str, String> {
        path.to_str().ok_or_else(|| {
            format!(
                "Windows Firewall cannot be given the path {}: it is not valid text.",
                path.display()
            )
        })
    }

    fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    /// COM on this thread while the value lives.
    struct Com {
        /// False when the thread already had COM in the other threading model, which serves as
        /// well and is not this value's to end.
        started: bool,
    }

    impl Com {
        fn start() -> Result<Self, String> {
            // Single-threaded, as ShellExecuteEx asks of its callers.
            let result =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            if result == RPC_E_CHANGED_MODE {
                return Ok(Self { started: false });
            }
            result
                .ok()
                .map_err(|e| format!("Could not start COM to reach Windows Firewall: {e}"))?;
            Ok(Self { started: true })
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.started {
                unsafe { CoUninitialize() };
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    //! A test run on a Mac has no Windows Firewall to pass.

    use super::Firewall;

    pub fn state() -> Result<Firewall, String> {
        Ok(Firewall::Open)
    }

    pub fn allow() -> Result<(), String> {
        Err("There is no Windows Firewall on this computer, so there is nothing to allow.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connected_profiles_decide() {
        let on = |bit| Profile { bit, enabled: true, block_all: false, allow_by_default: false };
        let off = |bit| Profile { enabled: false, ..on(bit) };
        let all_blocked = |bit| Profile { block_all: true, ..on(bit) };
        let open_by_default = |bit| Profile { allow_by_default: true, ..on(bit) };
        let rules = |allow, block| Rules { allow, block };
        // NET_FW_PROFILE2_ALL, what a rule for every profile holds.
        let all = 0x7fff_ffff;
        let cases = [
            ("no network", vec![], rules(0, 0), None),
            ("private, no rule", vec![on(PRIVATE)], rules(0, 0), Some(Fix::Allow)),
            ("private, allowed", vec![on(PRIVATE)], rules(PRIVATE, 0), None),
            ("private, allowed everywhere", vec![on(PRIVATE)], rules(all, 0), None),
            ("private, allowed on public", vec![on(PRIVATE)], rules(PUBLIC, 0), Some(Fix::Allow)),
            ("block beats allow", vec![on(PRIVATE)], rules(all, PRIVATE), Some(Fix::Allow)),
            ("blocked on public", vec![on(PRIVATE)], rules(PRIVATE, PUBLIC), None),
            ("firewall off", vec![off(PRIVATE)], rules(0, all), None),
            ("all incoming", vec![all_blocked(PRIVATE)], rules(all, 0), Some(Fix::AllowIncoming)),
            ("allowed by default", vec![open_by_default(PRIVATE)], rules(0, 0), None),
            ("public", vec![on(PUBLIC)], rules(PRIVATE, 0), Some(Fix::MakePrivate)),
            ("private and public", vec![on(PRIVATE), on(PUBLIC)], rules(PRIVATE, 0), None),
            ("both, no rule", vec![on(PRIVATE), on(PUBLIC)], rules(0, 0), Some(Fix::Allow)),
            ("domain", vec![on(DOMAIN)], rules(PRIVATE, 0), Some(Fix::AskAdministrator)),
        ];
        for (case, connected, rules, fix) in cases {
            let judged = match judge(&connected, rules) {
                Firewall::Open => None,
                Firewall::Blocked { fix, .. } => Some(fix),
            };
            assert_eq!(judged, fix, "{case}");
        }
    }

    /// Prints what Windows Firewall lets this test program receive. With no rule for the printed
    /// path it is blocked; a rule added with netsh for that path opens it.
    #[cfg(windows)]
    #[test]
    #[ignore = "reads this PC's firewall and networks"]
    fn prints_the_state_for_this_program() {
        let program = std::env::current_exe().expect("the path of this test program");
        let started = std::time::Instant::now();
        let state = state();
        println!("{} after {:?}: {state:?}", program.display(), started.elapsed());
    }
}
