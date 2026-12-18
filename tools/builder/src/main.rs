use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use builder_core::{
    canonicalize_for_process, confirm_cleanup, execute_cleanup, format_duration,
    load_cleanup_manifest, normalize_standard_command, parse_common_args, parse_tier_selection,
    plan_cleanup, print_cleanup_plan, print_standard_info, project_root_from_environment,
    standard_project_command, verify_cleanup_plan_authorization, ArtifactBundleEntry,
    ArtifactSourceKind, BuildError, BuildResult, BuildTier as Tier, CleanLevel, CleanPlan,
    CleanTargetSelection, CleanupManifest, Host, InfoLine, ProcessInfo, Runtime,
};

const PROJECT_ID: &str = "selfecho";
const PROJECT_NAME: &str = "selfEcho";
/// The Windows `[[bin]]` in Dev/windows/src-tauri/Cargo.toml and the Mac app's `PRODUCT_NAME`
/// in Dev/apple/project.yml.
const PROCESS_NAME: &str = "selfEcho";
const BUNDLE_ID: &str = "com.xuanbomiao.selfecho";
/// Windows keeps every packaged output inside the checkout, under this folder outside every
/// build and deep cleanup target: `-c` leaves the apps in place and running, and only purge
/// removes them.
const WINDOWS_OUTPUT_HOME: &str = "tools/builder/out";
/// Where a supervised clean used to park Windows outputs before they moved out of the Cargo
/// target; read only to bring them home.
const LEGACY_RESCUE_DIRECTORY: &str = "tools/builder/.rescue";
const PACKAGED_TIERS: [Tier; 3] = [Tier::Dist, Tier::Max, Tier::Release];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Configuration {
    Debug,
    Release,
}

impl Configuration {
    fn build_script_argument(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Release => "release",
        }
    }

    fn xcode_name(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Release => "Release",
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!();
            eprintln!("  SELFECHO BUILDER FAILED: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> BuildResult<()> {
    let args = parse_common_args()?;
    let root = project_root_from_environment(PROJECT_ID)?;
    let runtime = Runtime::new(root, &args)?;
    let command = if args.command.is_empty() {
        standard_project_command(&runtime, "selfEcho Builder")?
    } else {
        normalize_standard_command(&args.command)
    };
    let _operation_lock = if command_requires_operation_lock(&command) {
        Some(runtime.acquire_operation_lock()?)
    } else {
        None
    };
    if command_requires_adopted_outputs(&command) {
        adopt_legacy_windows_outputs(&runtime)?;
    }

    match command.as_slice() {
        [action] if action == "quit" => Ok(()),
        [action] if action == "dev" => dev(&runtime),
        [action, target] if action == "build" && target == "installer" => build_installer(&runtime),
        [action, selection] if action == "build" => {
            build_tiers(&runtime, &parse_tier_selection(selection)?)
        }
        [action] if action == "test" => test(&runtime),
        [action, tier] if action == "run" => run_tier(&runtime, tier),
        [action] if action == "kill" => kill_only(&runtime),
        [action] if action == "unlock" => kill_and_unlock(&runtime),
        [action] if action == "clean" => clean(&runtime, CleanLevel::Build),
        [action, level] if action == "clean" => clean(&runtime, CleanLevel::parse(level)?),
        [action] if action == "app-self" => build_app_self(&runtime),
        [action] if action == "reveal" => reveal(&runtime),
        [action] if action == "doctor" => doctor(&runtime),
        [action] if action == "info" => info(&runtime),
        [action] if action == "help" => {
            print_help();
            Ok(())
        }
        _ => Err(BuildError::new(format!(
            "unknown selfEcho builder command: {}",
            command.join(" ")
        ))),
    }
}

fn command_requires_operation_lock(command: &[String]) -> bool {
    command.first().is_some_and(|action| {
        matches!(
            action.as_str(),
            "dev" | "build" | "test" | "run" | "kill" | "unlock" | "clean" | "app-self"
        )
    })
}

/// Commands that read or write a packaged output, so Windows outputs left in their old homes
/// must be in the output home before they run. Purge is left out: it removes both homes, and
/// filling one first would change a target Builder General has already planned.
fn command_requires_adopted_outputs(command: &[String]) -> bool {
    match command {
        [action] => action == "clean",
        [action, value] => match action.as_str() {
            "clean" => CleanLevel::parse(value).is_ok_and(|level| level != CleanLevel::Purge),
            // `build installer` adopts first so an old same-name setup can
            // never overwrite the fresh installer.
            "build" => value == "installer" || parse_tier_selection(value).is_ok(),
            "run" => Tier::parse(value).is_ok(),
            _ => false,
        },
        _ => false,
    }
}

fn windows_app_dir(runtime: &Runtime) -> PathBuf {
    runtime.path("Dev/windows")
}

fn apple_dir(runtime: &Runtime) -> PathBuf {
    runtime.path("Dev/apple")
}

fn build_script(runtime: &Runtime) -> PathBuf {
    runtime.path("Dev/apple/scripts/build.sh")
}

/// The Tauri host is a Cargo workspace of its own, outside Dev/Cargo.toml.
fn tauri_target_root(runtime: &Runtime) -> PathBuf {
    runtime.path("Dev/windows/src-tauri/target")
}

/// `SELFECHO_BUILD_DIR` of build.sh: Xcode's DerivedData and SwiftPM's scratch.
fn apple_build_root(runtime: &Runtime) -> PathBuf {
    runtime.path("Dev/apple/build")
}

fn xcode_app(runtime: &Runtime, configuration: Configuration) -> PathBuf {
    apple_build_root(runtime)
        .join("DerivedData/Build/Products")
        .join(configuration.xcode_name())
        .join(format!("{PROCESS_NAME}.app"))
}

fn dmg_stage_root(runtime: &Runtime) -> PathBuf {
    apple_build_root(runtime).join("dmg")
}

fn pinned_environment(
    base: &[(String, Option<String>)],
    pins: &[(&str, &Path)],
) -> Vec<(String, Option<String>)> {
    let mut environment = base
        .iter()
        .filter(|(key, _)| !pins.iter().any(|(pin, _)| key.eq_ignore_ascii_case(pin)))
        .cloned()
        .collect::<Vec<_>>();
    for (key, value) in pins {
        environment.push(((*key).to_owned(), Some(value.display().to_string())));
    }
    environment
}

/// The launcher points `CARGO_TARGET_DIR` at the Builder's own target, so every product
/// Cargo run gets its owning workspace's target back. `Dev/target` holds the workspace's
/// tests and, on macOS, the core the Mac app links.
fn workspace_environment(
    runtime: &Runtime,
    base: &[(String, Option<String>)],
) -> BuildResult<Vec<(String, Option<String>)>> {
    let target = canonicalize_for_process(runtime.path("Dev"))?.join("target");
    if runtime.dry_run() {
        runtime.print_dry_run(&format!("pin CARGO_TARGET_DIR to {}", target.display()));
    }
    Ok(pinned_environment(base, &[("CARGO_TARGET_DIR", &target)]))
}

fn tauri_environment(
    runtime: &Runtime,
    base: &[(String, Option<String>)],
) -> BuildResult<Vec<(String, Option<String>)>> {
    let target = canonicalize_for_process(runtime.path("Dev/windows/src-tauri"))?.join("target");
    if runtime.dry_run() {
        runtime.print_dry_run(&format!("pin CARGO_TARGET_DIR to {}", target.display()));
    }
    Ok(pinned_environment(base, &[("CARGO_TARGET_DIR", &target)]))
}

/// build.sh reads both variables, and falls back to these same folders without them.
fn apple_environment(
    runtime: &Runtime,
    base: &[(String, Option<String>)],
) -> BuildResult<Vec<(String, Option<String>)>> {
    let target = canonicalize_for_process(runtime.path("Dev"))?.join("target");
    let build = canonicalize_for_process(apple_dir(runtime))?.join("build");
    if runtime.dry_run() {
        runtime.print_dry_run(&format!(
            "pin CARGO_TARGET_DIR to {} and SELFECHO_BUILD_DIR to {}",
            target.display(),
            build.display()
        ));
    }
    Ok(pinned_environment(
        base,
        &[
            ("CARGO_TARGET_DIR", &target),
            ("SELFECHO_BUILD_DIR", &build),
        ],
    ))
}

/// Builds the core, its Swift bindings, the Xcode project and the Mac app through the
/// project's own script, so a Builder build and a hand build are the same build.
fn build_mac_app(
    runtime: &Runtime,
    configuration: Configuration,
    tier_environment: &[(String, Option<String>)],
) -> BuildResult<PathBuf> {
    let environment = apple_environment(runtime, tier_environment)?;
    let script = build_script(runtime);
    runtime.run(
        "zsh",
        [
            script.as_os_str(),
            OsStr::new(configuration.build_script_argument()),
        ],
        &apple_dir(runtime),
        &environment,
    )?;
    Ok(xcode_app(runtime, configuration))
}

fn verify_app_signature(runtime: &Runtime, app: &Path) -> BuildResult<()> {
    runtime.run(
        "codesign",
        [
            OsStr::new("--verify"),
            OsStr::new("--deep"),
            OsStr::new("--strict"),
            app.as_os_str(),
        ],
        runtime.root(),
        &[],
    )
}

/// Each tier must launch the companion compiled with that exact host.
fn windows_pair(host: &Path) -> [PathBuf; 2] {
    [host.to_owned(), host.with_extension("Window.exe")]
}

fn windows_app_binary(runtime: &Runtime, profile: &str) -> PathBuf {
    tauri_target_root(runtime)
        .join(profile)
        .join(format!("{PROCESS_NAME}{}", runtime.host().exe_suffix()))
}

fn artifact_root(runtime: &Runtime) -> BuildResult<PathBuf> {
    runtime.artifact_path(PROJECT_ID, ".")
}

fn tier_output_name(runtime: &Runtime, tier: Tier) -> String {
    match runtime.host() {
        Host::Windows => format!("{PROCESS_NAME}-{}.exe", tier.output_label()),
        Host::Macos => format!("{PROCESS_NAME}-{}.app", tier.output_label()),
    }
}

fn windows_output_path(runtime: &Runtime, relative: impl AsRef<Path>) -> PathBuf {
    runtime.path(WINDOWS_OUTPUT_HOME).join(relative)
}

fn tier_root(runtime: &Runtime) -> BuildResult<PathBuf> {
    match runtime.host() {
        Host::Windows => Ok(windows_output_path(runtime, "tiers")),
        Host::Macos => Ok(artifact_root(runtime)?.join("tiers")),
    }
}

fn tier_relative(runtime: &Runtime, tier: Tier) -> PathBuf {
    PathBuf::from("tiers")
        .join(tier.key())
        .join(tier_output_name(runtime, tier))
}

fn tier_output(runtime: &Runtime, tier: Tier) -> BuildResult<PathBuf> {
    Ok(tier_root(runtime)?
        .join(tier.key())
        .join(tier_output_name(runtime, tier)))
}

/// The executable a running copy of a tier shows in the process table.
fn tier_process_path(runtime: &Runtime, tier: Tier) -> BuildResult<PathBuf> {
    let output = tier_output(runtime, tier)?;
    Ok(match runtime.host() {
        Host::Windows => output,
        Host::Macos => macos_app_executable(&output),
    })
}

fn installer_root(runtime: &Runtime) -> BuildResult<PathBuf> {
    Ok(artifact_root(runtime)?.join("installer"))
}

fn self_use_root(runtime: &Runtime) -> BuildResult<PathBuf> {
    Ok(artifact_root(runtime)?.join("self-use"))
}

fn windows_installer_home(runtime: &Runtime) -> PathBuf {
    windows_output_path(runtime, "installers")
}

fn macos_app_executable(app: &Path) -> PathBuf {
    app.join("Contents/MacOS").join(PROCESS_NAME)
}

fn free_app(runtime: &Runtime) -> BuildResult<()> {
    println!();
    println!("  [Kill] Freeing selfEcho ...");
    let products = ordinary_product_process_paths(runtime)?;
    let mut roots = vec![tier_root(runtime)?];
    match runtime.host() {
        Host::Windows => roots.push(tauri_target_root(runtime)),
        Host::Macos => {
            roots.push(apple_build_root(runtime));
            roots.push(self_use_root(runtime)?);
            roots.push(installer_root(runtime)?);
        }
    }
    ensure_paths_only_contain_allowed_processes(
        runtime,
        &roots,
        &products,
        "before stopping selfEcho",
    )?;
    stop_exact_product_processes(runtime, &products, PROJECT_NAME)?;
    ensure_paths_only_contain_allowed_processes(runtime, &roots, &[], "after stopping selfEcho")?;
    Ok(())
}

/// A copy started from a path the Builder does not manage is the user's own selfEcho.
/// The Mac app would open the same store beside it, and on Windows the new copy would
/// hand over to it and quit, so the Builder stops rather than start a second one.
fn ensure_no_other_selfecho(runtime: &Runtime, stage: &str) -> BuildResult<()> {
    if runtime.dry_run() {
        runtime.print_dry_run(&format!(
            "verify no selfEcho outside the Builder's outputs is running {stage}"
        ));
        return Ok(());
    }
    let managed = allowed_process_keys(runtime, &ordinary_product_process_paths(runtime)?);
    let others = runtime
        .processes()?
        .into_iter()
        .filter(|process| {
            is_selfecho_executable(runtime.host(), Path::new(&process.executable))
                && !managed.contains(&process_path_key(runtime, Path::new(&process.executable)))
        })
        .collect::<Vec<_>>();
    if others.is_empty() {
        return Ok(());
    }
    let labels = others
        .iter()
        .map(|process| format!("{} (PID {})", process.executable, process.pid))
        .collect::<Vec<_>>()
        .join(", ");
    Err(BuildError::new(format!(
        "selfEcho is already running from {labels}; quit it before starting another copy {stage}"
    )))
}

fn is_selfecho_executable(host: Host, executable: &Path) -> bool {
    let Some(name) = executable.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    match host {
        Host::Macos => name == PROCESS_NAME,
        Host::Windows => {
            let stem = name.len().checked_sub(4).and_then(|end| {
                let (stem, extension) = (name.get(..end)?, name.get(end..)?);
                extension.eq_ignore_ascii_case(".exe").then_some(stem)
            });
            stem.is_some_and(|stem| {
                stem.eq_ignore_ascii_case(PROCESS_NAME)
                    || PACKAGED_TIERS.iter().any(|tier| {
                        stem.eq_ignore_ascii_case(&format!(
                            "{PROCESS_NAME}-{}",
                            tier.output_label()
                        ))
                    })
            })
        }
    }
}

fn dev(runtime: &Runtime) -> BuildResult<()> {
    match runtime.host() {
        Host::Windows => {
            runtime.ensure_node_modules(&windows_app_dir(runtime))?;
            free_app(runtime)?;
            ensure_no_other_selfecho(runtime, "for the dev session")?;
            println!();
            println!("  [Dev] WPF + Rust host");
            let environment = tauri_environment(runtime, &[])?;
            runtime.run(
                "npm",
                ["run", "dev"],
                &windows_app_dir(runtime),
                &environment,
            )
        }
        Host::Macos => {
            free_app(runtime)?;
            let (app, _) = runtime.phase("DEV - core + Xcode Debug", || {
                build_mac_app(runtime, Configuration::Debug, &[])
            })?;
            // Xcode's Run passes the same flag: a demo core, never the real store or folder.
            runtime.run(
                "open",
                [
                    OsStr::new("-n"),
                    app.as_os_str(),
                    OsStr::new("--args"),
                    OsStr::new("--demo"),
                ],
                runtime.root(),
                &[],
            )
        }
    }
}

/// Builds never take an upfront kill: a running packaged copy stays alive
/// through compilation and is displaced only by its own pack step, which
/// relaunches it as soon as the new copy is in place.
fn build_tiers(runtime: &Runtime, tiers: &[Tier]) -> BuildResult<()> {
    if tiers.is_empty() {
        return Err(BuildError::new("at least one build tier is required"));
    }
    if runtime.host() == Host::Windows {
        runtime.ensure_node_modules(&windows_app_dir(runtime))?;
        stop_exact_product_processes(
            runtime,
            &windows_pair(&windows_app_binary(runtime, "release")),
            "selfEcho release app",
        )?;
    }
    runtime.total(|| {
        let mut results: Vec<(Tier, Duration, u64)> = Vec::new();
        for (index, tier) in tiers.iter().copied().enumerate() {
            let tier_environment = tier.release_environment(runtime.host());
            let start = Instant::now();
            let label = format!(
                "[{}/{}] {} APP",
                index + 1,
                tiers.len(),
                tier.output_label().to_ascii_uppercase()
            );
            let (size_mb, displaced) = match runtime.host() {
                Host::Windows => {
                    let environment = tauri_environment(runtime, &tier_environment)?;
                    runtime.phase(&format!("{label} - WPF + Rust host"), || {
                        runtime.run(
                            "npx",
                            ["tauri", "build", "--no-bundle"],
                            &windows_app_dir(runtime),
                            &environment,
                        )
                    })?;
                    pack_windows_tier(runtime, tier)?
                }
                Host::Macos => {
                    let (app, _) = runtime
                        .phase(&format!("{label} - core + Xcode Release"), || {
                            build_mac_app(runtime, Configuration::Release, &tier_environment)
                        })?;
                    pack_mac_tier(runtime, tier, &app)?
                }
            };
            if displaced {
                launch_tier(runtime, tier)?;
            }
            results.push((tier, start.elapsed(), size_mb));
        }

        println!();
        println!("  ===== SELECTED TIERS BUILT OK =====");
        for (tier, elapsed, size_mb) in results {
            println!(
                "  {:<9} {}  {} MB",
                tier.output_label(),
                format_duration(elapsed),
                size_mb
            );
        }
        Ok(())
    })
}

/// Packs the built app into the tier's copy. Returns the executable's size and
/// whether a running instance of that copy had to be stopped for the overwrite;
/// the caller relaunches it once the pack is complete.
fn pack_windows_tier(runtime: &Runtime, tier: Tier) -> BuildResult<(u64, bool)> {
    let source = windows_app_binary(runtime, "release");
    let destination = tier_output(runtime, tier)?;
    stop_exact_product_processes(runtime, &windows_pair(&source), "selfEcho release app")?;
    let displaced = stop_exact_product_processes(
        runtime,
        &windows_pair(&destination),
        &format!("selfEcho {} tier", tier.output_label()),
    )?;
    runtime.create_directory(parent_directory(&destination)?)?;
    runtime.copy_file(
        &source.with_extension("Window.exe"),
        &destination.with_extension("Window.exe"),
    )?;
    runtime.copy_file(&source, &destination)?;
    let size_mb = runtime.file_size_mb(&destination)?;
    runtime.print_artifact(
        &destination,
        &format!("PACKAGED - selfEcho {}", tier.output_label()),
    )?;
    Ok((size_mb, displaced))
}

fn pack_mac_tier(runtime: &Runtime, tier: Tier, app: &Path) -> BuildResult<(u64, bool)> {
    verify_app_signature(runtime, app)?;
    let relative = tier_relative(runtime, tier);
    let destination = runtime.artifact_path(PROJECT_ID, &relative)?;
    let built = macos_app_executable(app);
    let packaged = macos_app_executable(&destination);
    ensure_paths_only_contain_allowed_processes(
        runtime,
        &[app.to_path_buf(), destination.clone()],
        &[built.clone(), packaged.clone()],
        "before publishing the tier app",
    )?;
    stop_exact_product_processes(runtime, &[built], "selfEcho Xcode product")?;
    let displaced = stop_exact_product_processes(
        runtime,
        &[packaged],
        &format!("selfEcho {} tier", tier.output_label()),
    )?;
    let published = runtime.publish_artifact_directory(PROJECT_ID, app, &relative)?;
    let size_mb = runtime.file_size_mb(&macos_app_executable(&published))?;
    runtime.print_artifact(
        &published,
        &format!("PACKAGED - selfEcho {}", tier.output_label()),
    )?;
    Ok((size_mb, displaced))
}

fn launch_tier(runtime: &Runtime, tier: Tier) -> BuildResult<()> {
    let output = tier_output(runtime, tier)?;
    match runtime.host() {
        Host::Windows => runtime.launch(&output),
        Host::Macos => runtime.launch_macos_app(&output),
    }
}

fn build_installer(runtime: &Runtime) -> BuildResult<()> {
    match runtime.host() {
        Host::Windows => build_windows_installer(runtime),
        Host::Macos => build_macos_installer(runtime),
    }
}

fn build_windows_installer(runtime: &Runtime) -> BuildResult<()> {
    runtime.ensure_node_modules(&windows_app_dir(runtime))?;
    // The installer relinks only the release app binary; running packaged
    // tier copies never block it and stay up.
    stop_exact_product_processes(
        runtime,
        &windows_pair(&windows_app_binary(runtime, "release")),
        "selfEcho release app",
    )?;
    let release_environment = Tier::Release.release_environment(runtime.host());
    let environment = tauri_environment(runtime, &release_environment)?;
    runtime.total(|| {
        runtime.phase("INSTALLER - WPF + Rust host + NSIS setup", || {
            runtime.run(
                "npx",
                ["tauri", "build", "--bundles", "nsis"],
                &windows_app_dir(runtime),
                &environment,
            )
        })?;
        let setup = newest_windows_setup(
            runtime,
            &tauri_target_root(runtime).join("release/bundle/nsis"),
        )?;
        let destination = windows_installer_home(runtime).join(artifact_name(&setup)?);
        ensure_exact_paths_not_running(
            runtime,
            &[setup.clone(), destination.clone()],
            "while keeping the Windows installer",
        )?;
        ensure_paths_only_contain_allowed_processes(
            runtime,
            &[setup.clone(), destination.clone()],
            &[],
            "while keeping the Windows installer",
        )?;
        runtime.wait_unlocked(&setup)?;
        runtime.wait_unlocked(&destination)?;
        runtime.create_directory(parent_directory(&destination)?)?;
        runtime.copy_file(&setup, &destination)?;
        runtime.print_artifact(&destination, "INSTALLER SUCCESS")?;
        runtime.reveal(&destination)
    })
}

/// The Release app and a disk image holding it beside an Applications link, published
/// together as one installer generation.
fn build_macos_installer(runtime: &Runtime) -> BuildResult<()> {
    ensure_publish_images_unmounted(runtime)?;
    let release_environment = Tier::Release.release_environment(runtime.host());
    runtime.total(|| {
        let (app, _) = runtime.phase("[1/2] APP - core + Xcode Release", || {
            build_mac_app(runtime, Configuration::Release, &release_environment)
        })?;
        verify_app_signature(runtime, &app)?;
        let version = app_version(runtime, &app)?;
        let dmg_name = PathBuf::from(format!("{PROJECT_NAME}_{version}_aarch64.dmg"));
        let (dmg, _) = runtime.phase("[2/2] DISK IMAGE - hdiutil", || {
            make_disk_image(runtime, &app, &dmg_name)
        })?;
        ensure_publish_images_unmounted(runtime)?;

        let installer_relative = Path::new("installer/macos");
        let app_entry = artifact_name(&app)?;
        let app_destination = runtime
            .artifact_path(PROJECT_ID, installer_relative)?
            .join(&app_entry);
        let app_processes = vec![
            macos_app_executable(&app),
            macos_app_executable(&app_destination),
        ];
        ensure_paths_only_contain_allowed_processes(
            runtime,
            &[app.clone(), app_destination.clone()],
            &app_processes,
            "before publishing the macOS installer",
        )?;
        stop_exact_product_processes(runtime, &app_processes, PROJECT_NAME)?;
        ensure_paths_only_contain_allowed_processes(
            runtime,
            &[app.clone(), app_destination],
            &[],
            "after stopping the old installer app",
        )?;
        let published = runtime.publish_artifact_bundle(
            PROJECT_ID,
            installer_relative,
            &[
                ArtifactBundleEntry {
                    source: &app,
                    relative: &app_entry,
                    kind: ArtifactSourceKind::Directory,
                },
                ArtifactBundleEntry {
                    source: &dmg,
                    relative: &dmg_name,
                    kind: ArtifactSourceKind::File,
                },
            ],
        )?;
        let published_dmg = published.join(&dmg_name);
        runtime.print_artifact(&published_dmg, "INSTALLER SUCCESS")?;
        runtime.reveal(&published_dmg)
    })
}

fn app_version(runtime: &Runtime, app: &Path) -> BuildResult<String> {
    let plist = app.join("Contents/Info.plist");
    let version = runtime.capture(
        "/usr/libexec/PlistBuddy",
        [
            OsStr::new("-c"),
            OsStr::new("Print :CFBundleShortVersionString"),
            plist.as_os_str(),
        ],
        runtime.root(),
        &[],
    )?;
    if runtime.dry_run() {
        return Ok("<version>".to_owned());
    }
    let version = version.trim();
    if version.is_empty()
        || !version
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '.')
    {
        return Err(BuildError::new(format!(
            "{} has no usable CFBundleShortVersionString: {version:?}",
            plist.display()
        )));
    }
    Ok(version.to_owned())
}

fn make_disk_image(runtime: &Runtime, app: &Path, dmg_name: &Path) -> BuildResult<PathBuf> {
    let root = dmg_stage_root(runtime);
    let stage = root.join("stage");
    let dmg = root.join(dmg_name);
    runtime.require_disk_images_unmounted(std::slice::from_ref(&root))?;
    runtime.remove_directory(&stage)?;
    runtime.remove_file(&dmg)?;
    runtime.create_directory(&stage)?;
    runtime.run(
        "ditto",
        [app.as_os_str(), stage.join(artifact_name(app)?).as_os_str()],
        runtime.root(),
        &[],
    )?;
    runtime.run(
        "ln",
        [
            OsStr::new("-s"),
            OsStr::new("/Applications"),
            stage.join("Applications").as_os_str(),
        ],
        runtime.root(),
        &[],
    )?;
    runtime.run(
        "hdiutil",
        [
            OsStr::new("create"),
            OsStr::new("-volname"),
            OsStr::new(PROJECT_NAME),
            OsStr::new("-srcfolder"),
            stage.as_os_str(),
            OsStr::new("-format"),
            OsStr::new("UDZO"),
            dmg.as_os_str(),
        ],
        runtime.root(),
        &[],
    )?;
    runtime.remove_directory(&stage)?;
    Ok(dmg)
}

fn test(runtime: &Runtime) -> BuildResult<()> {
    let workspace = workspace_environment(runtime, &[])?;
    match runtime.host() {
        Host::Windows => {
            runtime.ensure_node_modules(&windows_app_dir(runtime))?;
            let tauri = tauri_environment(runtime, &[])?;
            runtime.total(|| {
                runtime.phase("[1/5] RUST - cargo test (workspace)", || {
                    runtime.run(
                        "cargo",
                        ["test", "--workspace"],
                        &runtime.path("Dev"),
                        &workspace,
                    )
                })?;
                runtime.phase("[2/5] TAURI HOST - cargo test", || {
                    runtime.run(
                        "cargo",
                        ["test"],
                        &runtime.path("Dev/windows/src-tauri"),
                        &tauri,
                    )
                })?;
                runtime.phase("[3/5] NATIVE WINDOW - WPF", || {
                    runtime.run(
                        "powershell.exe",
                        [
                            "-NoProfile",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-File",
                            "native/tests/check.ps1",
                            "-OutputDirectory",
                            "src-tauri/target/native-tests",
                        ],
                        &windows_app_dir(runtime),
                        &[],
                    )
                })?;
                runtime.phase("[4/5] BROWSER PREVIEW - TypeScript", || {
                    runtime.run("npm", ["run", "check"], &windows_app_dir(runtime), &[])
                })?;
                runtime.phase("[5/5] BROWSER PREVIEW - Vitest", || {
                    runtime.run("npm", ["test"], &windows_app_dir(runtime), &[])
                })?;
                println!();
                println!("  ===== ALL TESTS PASSED =====");
                Ok(())
            })
        }
        Host::Macos => {
            let apple = apple_environment(runtime, &[])?;
            let script = build_script(runtime);
            runtime.total(|| {
                runtime.phase("[1/2] RUST - cargo test (workspace)", || {
                    runtime.run(
                        "cargo",
                        ["test", "--workspace"],
                        &runtime.path("Dev"),
                        &workspace,
                    )
                })?;
                runtime.phase("[2/2] SWIFT - SelfEchoKit tests", || {
                    runtime.run(
                        "zsh",
                        [script.as_os_str(), OsStr::new("test")],
                        &apple_dir(runtime),
                        &apple,
                    )
                })?;
                println!();
                println!("  ===== ALL TESTS PASSED =====");
                Ok(())
            })
        }
    }
}

fn run_tier(runtime: &Runtime, value: &str) -> BuildResult<()> {
    if value.eq_ignore_ascii_case("dev") {
        return Err(BuildError::new(match runtime.host() {
            Host::Windows => {
                "the debug app is not a packaged tier; use `builder dev` instead of `builder run dev`"
            }
            Host::Macos => "macOS has no separate debug artifact; use `builder dev`",
        }));
    }
    let tier = Tier::parse(value)?;
    let output = tier_output(runtime, tier)?;
    if !runtime.dry_run() && !output.exists() {
        return Err(BuildError::new(format!(
            "selfEcho {} has not been built: {} is missing; run `builder build {}` first",
            tier.output_label(),
            output.display(),
            tier.key()
        )));
    }
    free_app(runtime)?;
    ensure_no_other_selfecho(runtime, &format!("for selfEcho {}", tier.output_label()))?;
    launch_tier(runtime, tier)
}

fn kill_only(runtime: &Runtime) -> BuildResult<()> {
    free_app(runtime)
}

fn kill_and_unlock(runtime: &Runtime) -> BuildResult<()> {
    kill_only(runtime)?;
    match runtime.host() {
        Host::Windows => {
            for profile in ["release", "debug"] {
                for file in windows_pair(&windows_app_binary(runtime, profile)) {
                    runtime.wait_unlocked(&file)?;
                }
            }
            for tier in PACKAGED_TIERS {
                for file in windows_pair(&tier_output(runtime, tier)?) {
                    runtime.wait_unlocked(&file)?;
                }
            }
            Ok(())
        }
        Host::Macos => {
            runtime.kill_installed_app(Path::new("/Applications/selfEcho.app"))?;
            Ok(())
        }
    }
}

fn cleanup_manifest(runtime: &Runtime) -> BuildResult<CleanupManifest> {
    let manifest = load_cleanup_manifest(runtime.root())?;
    if manifest.project() != PROJECT_ID {
        return Err(BuildError::new(format!(
            "cleanup manifest project {:?} does not match {PROJECT_ID:?}",
            manifest.project()
        )));
    }
    Ok(manifest)
}

fn clean(runtime: &Runtime, level: CleanLevel) -> BuildResult<()> {
    let manifest = cleanup_manifest(runtime)?;
    let plan = plan_cleanup(runtime, &manifest, level, CleanTargetSelection::Project)?;
    print_cleanup_plan(&plan);
    verify_cleanup_plan_authorization(&plan)?;
    if !plan.has_ready_targets() {
        execute_cleanup(runtime, &plan)?.require_success()?;
        runtime.mark_cleanup_succeeded()?;
        return Ok(());
    }

    let products = cleanup_product_process_paths(runtime, level)?;
    ensure_cleanup_process_safety(runtime, &plan, &products, "before confirmation")?;
    ensure_cleanup_images_unmounted(runtime, level)?;
    if !confirm_cleanup(runtime, &plan)? {
        println!("  Clean cancelled; no outputs were removed.");
        return Ok(());
    }

    ensure_cleanup_process_safety(runtime, &plan, &products, "after confirmation")?;
    ensure_cleanup_images_unmounted(runtime, level)?;
    stop_exact_product_processes(runtime, &products, PROJECT_NAME)?;
    adopt_built_installers(runtime, level)?;
    ensure_cleanup_process_safety(runtime, &plan, &[], "before deletion")?;
    ensure_cleanup_images_unmounted(runtime, level)?;
    execute_cleanup(runtime, &plan)?.require_success()?;
    runtime.mark_cleanup_succeeded()?;
    if runtime.dry_run() {
        println!("  Cleanup dry run complete.");
    } else {
        println!("  Clean complete.");
    }
    Ok(())
}

/// Every selfEcho executable inside the checkout's build outputs.
fn managed_target_app_process_paths(runtime: &Runtime) -> BuildResult<Vec<PathBuf>> {
    let mut paths = Vec::new();
    match runtime.host() {
        Host::Windows => {
            for profile in ["debug", "release"] {
                paths.extend(windows_pair(&windows_app_binary(runtime, profile)));
            }
            // Tiers packed into the target before the output home moved out of it.
            for tier in PACKAGED_TIERS {
                paths.push(
                    tauri_target_root(runtime)
                        .join("builder-tiers")
                        .join(tier.key())
                        .join(tier_output_name(runtime, tier)),
                );
            }
        }
        Host::Macos => {
            for configuration in [Configuration::Debug, Configuration::Release] {
                paths.push(macos_app_executable(&xcode_app(runtime, configuration)));
            }
            // Apps a hand build or an earlier session copied out of DerivedData.
            for app in direct_entries_with_suffix(&apple_build_root(runtime), ".app", true)? {
                paths.push(macos_app_executable(&app));
            }
        }
    }
    Ok(paths)
}

/// Every selfEcho executable the Builder published outside the build outputs.
fn durable_product_process_paths(runtime: &Runtime) -> BuildResult<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for tier in PACKAGED_TIERS {
        let process = tier_process_path(runtime, tier)?;
        match runtime.host() {
            Host::Windows => paths.extend(windows_pair(&process)),
            Host::Macos => paths.push(process),
        }
    }
    if runtime.host() == Host::Macos {
        for root in [
            self_use_root(runtime)?,
            installer_root(runtime)?.join("macos"),
        ] {
            for app in direct_entries_with_suffix(&root, ".app", true)? {
                paths.push(macos_app_executable(&app));
            }
        }
    }
    Ok(paths)
}

fn ordinary_product_process_paths(runtime: &Runtime) -> BuildResult<Vec<PathBuf>> {
    let mut paths = managed_target_app_process_paths(runtime)?;
    paths.extend(durable_product_process_paths(runtime)?);
    Ok(paths)
}

fn cleanup_product_process_paths(
    runtime: &Runtime,
    level: CleanLevel,
) -> BuildResult<Vec<PathBuf>> {
    let mut paths = managed_target_app_process_paths(runtime)?;
    if level == CleanLevel::Purge {
        paths.extend(durable_product_process_paths(runtime)?);
    }
    Ok(paths)
}

fn process_path_key(runtime: &Runtime, path: &Path) -> String {
    let resolved = canonicalize_for_process(path).unwrap_or_else(|_| path.to_path_buf());
    let normalized = resolved.to_string_lossy().replace('\\', "/");
    if runtime.host() == Host::Windows {
        normalized.to_ascii_lowercase()
    } else {
        normalized
    }
}

fn allowed_process_keys(runtime: &Runtime, paths: &[PathBuf]) -> HashSet<String> {
    paths
        .iter()
        .map(|path| process_path_key(runtime, path))
        .collect()
}

fn exact_product_processes(runtime: &Runtime, paths: &[PathBuf]) -> BuildResult<Vec<ProcessInfo>> {
    let allowed = allowed_process_keys(runtime, paths);
    Ok(runtime
        .processes()?
        .into_iter()
        .filter(|process| {
            !process.executable.is_empty()
                && allowed.contains(&process_path_key(runtime, Path::new(&process.executable)))
        })
        .collect())
}

fn ensure_exact_paths_not_running(
    runtime: &Runtime,
    paths: &[PathBuf],
    stage: &str,
) -> BuildResult<()> {
    if paths.is_empty() {
        return Ok(());
    }
    if runtime.dry_run() {
        runtime.print_dry_run(&format!(
            "verify exact executable paths are not running {stage}: {}",
            paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(" | ")
        ));
        return Ok(());
    }
    let running = exact_product_processes(runtime, paths)?;
    if running.is_empty() {
        return Ok(());
    }
    let labels = running
        .iter()
        .map(|process| format!("{} (PID {})", process.name, process.pid))
        .collect::<Vec<_>>()
        .join(", ");
    Err(BuildError::new(format!(
        "selfEcho cannot continue {stage}: executable is running: {labels}; close it and retry"
    )))
}

/// Stops processes running exactly these executables and waits for their file
/// locks to clear. Returns whether any process had to be stopped, so a pack
/// step can relaunch precisely what it displaced.
fn stop_exact_product_processes(
    runtime: &Runtime,
    paths: &[PathBuf],
    label: &str,
) -> BuildResult<bool> {
    if paths.is_empty() {
        return Ok(false);
    }
    if runtime.dry_run() {
        runtime.print_dry_run(&format!(
            "stop exact selfEcho product executables only: {}",
            paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(" | ")
        ));
        if runtime.host() == Host::Windows {
            for path in paths.iter().filter(|path| path.is_file()) {
                runtime.wait_unlocked(path)?;
            }
        }
        return Ok(false);
    }
    let processes = exact_product_processes(runtime, paths)?;
    let stopped = runtime.kill_processes(&processes, label)? > 0;
    if runtime.host() == Host::Windows {
        for path in paths.iter().filter(|path| path.is_file()) {
            runtime.wait_unlocked(path)?;
        }
    }
    Ok(stopped)
}

fn ensure_paths_only_contain_allowed_processes(
    runtime: &Runtime,
    scopes: &[PathBuf],
    allowed_products: &[PathBuf],
    stage: &str,
) -> BuildResult<()> {
    if scopes.is_empty() {
        return Ok(());
    }
    if runtime.dry_run() {
        let policy = if allowed_products.is_empty() {
            "require no matching process"
        } else {
            "block installers and unknown processes; allow only exact selfEcho executables"
        };
        runtime.print_dry_run(&format!("inspect managed paths {stage}; {policy}"));
        return Ok(());
    }
    let needles = scopes
        .iter()
        .map(|path| {
            if path.is_file() {
                process_file_needle(path)
            } else {
                process_directory_needle(path)
            }
        })
        .collect::<Vec<_>>();
    let allowed = allowed_process_keys(runtime, allowed_products);
    let blockers = runtime
        .processes_matching(&needles)?
        .into_iter()
        .filter(|process| {
            process.executable.is_empty()
                || !allowed.contains(&process_path_key(runtime, Path::new(&process.executable)))
        })
        .collect::<Vec<_>>();
    if blockers.is_empty() {
        return Ok(());
    }
    let labels = blockers
        .iter()
        .map(|process| {
            format!(
                "{} (PID {}, executable {:?})",
                process.name, process.pid, process.executable
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    Err(BuildError::new(format!(
        "selfEcho cannot continue {stage}: managed outputs are used by an installer or unknown process: {labels}; close it and retry"
    )))
}

fn ensure_cleanup_process_safety(
    runtime: &Runtime,
    plan: &CleanPlan,
    allowed_products: &[PathBuf],
    stage: &str,
) -> BuildResult<()> {
    let scopes = plan
        .targets
        .iter()
        .filter(|target| target.present)
        .map(|target| target.path.clone())
        .collect::<Vec<_>>();
    ensure_paths_only_contain_allowed_processes(runtime, &scopes, allowed_products, stage)
}

fn parent_directory(path: &Path) -> BuildResult<&Path> {
    path.parent()
        .ok_or_else(|| BuildError::new(format!("path has no parent directory: {}", path.display())))
}

/// Before the output home moved out of the Cargo target, Windows outputs lived in
/// `Dev/windows/src-tauri/target/builder-{tiers,installers}/`, and a supervised clean parked
/// them in the rescue directory. Brings any found there into the output home; a copy already
/// in the home was built later and wins. The old target homes are only copied from, since a
/// running tier holds its file there and the next clean removes them; parked copies are moved.
fn adopt_legacy_windows_outputs(runtime: &Runtime) -> BuildResult<()> {
    if runtime.host() != Host::Windows {
        return Ok(());
    }
    let parked = runtime.path(LEGACY_RESCUE_DIRECTORY);
    let old_target = tauri_target_root(runtime);
    let mut moves = Vec::new();
    for tier in PACKAGED_TIERS {
        let name = tier_output_name(runtime, tier);
        let home = tier_output(runtime, tier)?;
        let parked_tier = parked.join("tiers").join(tier.key()).join(&name);
        let old_tier = old_target
            .join("builder-tiers")
            .join(tier.key())
            .join(&name);
        moves.push((parked_tier, home.clone(), true));
        moves.push((old_tier, home, false));
    }
    let installers = windows_installer_home(runtime);
    for (root, move_source) in [
        (parked.join("installers"), true),
        (old_target.join("builder-installers"), false),
    ] {
        for setup in direct_entries_with_suffix(&root, ".exe", false)? {
            let name = artifact_name(&setup)?;
            moves.push((setup, installers.join(name), move_source));
        }
    }
    moves.retain(|(source, destination, move_source)| {
        source.is_file() && (*move_source || !destination.exists())
    });
    if moves.is_empty() && !parked.exists() {
        return Ok(());
    }
    if runtime.dry_run() {
        runtime.print_dry_run(&format!(
            "move legacy Windows outputs into {}",
            runtime.path(WINDOWS_OUTPUT_HOME).display()
        ));
        return Ok(());
    }
    for (source, destination, move_source) in moves {
        if !destination.exists() {
            runtime.create_directory(parent_directory(&destination)?)?;
            runtime.copy_file(&source, &destination)?;
            println!("  [Adopt] kept {}", destination.display());
        }
        if move_source {
            runtime.remove_file(&source)?;
        }
    }
    if !parked.exists() {
        return Ok(());
    }
    require_empty_rescue_root(&parked)?;
    runtime.remove_directory(&parked)
}

fn require_empty_rescue_root(root: &Path) -> BuildResult<()> {
    let mut remaining = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).map_err(|error| {
            BuildError::new(format!("failed to read {}: {error}", directory.display()))
        })? {
            let path = entry
                .map_err(|error| {
                    BuildError::new(format!("failed to read {}: {error}", directory.display()))
                })?
                .path();
            if path.is_dir() {
                pending.push(path);
            } else {
                remaining.push(path.display().to_string());
            }
        }
    }
    if remaining.is_empty() {
        return Ok(());
    }
    Err(BuildError::new(format!(
        "unrecognized files remain in the Builder rescue directory: {}",
        remaining.join(", ")
    )))
}

/// Keeps a setup a hand `npm run build` left in the Tauri target, which a build or
/// deep cleanup is about to delete; a same-name copy in the installer home is the
/// durable one. The macOS installer is published by the command that builds it,
/// so nothing there waits for adoption. A purge removes published outputs anyway.
fn adopt_built_installers(runtime: &Runtime, level: CleanLevel) -> BuildResult<()> {
    if level == CleanLevel::Purge || runtime.host() != Host::Windows {
        return Ok(());
    }
    let home = windows_installer_home(runtime);
    for setup in direct_entries_with_suffix(
        &tauri_target_root(runtime).join("release/bundle/nsis"),
        ".exe",
        false,
    )? {
        let destination = home.join(artifact_name(&setup)?);
        if destination.is_file() {
            continue;
        }
        runtime.create_directory(&home)?;
        runtime.copy_file(&setup, &destination)?;
        if !runtime.dry_run() {
            println!("  [Adopt] kept installer {}", destination.display());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn metadata_is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_type().is_symlink()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn metadata_is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn ensure_cleanup_images_unmounted(runtime: &Runtime, level: CleanLevel) -> BuildResult<()> {
    if runtime.host() != Host::Macos {
        return Ok(());
    }
    let mut roots = vec![apple_build_root(runtime)];
    if level == CleanLevel::Purge {
        roots.push(artifact_root(runtime)?);
    }
    runtime.require_disk_images_unmounted(&roots)
}

fn ensure_publish_images_unmounted(runtime: &Runtime) -> BuildResult<()> {
    runtime.require_disk_images_unmounted(&[
        dmg_stage_root(runtime),
        installer_root(runtime)?.join("macos"),
    ])
}

fn build_app_self(runtime: &Runtime) -> BuildResult<()> {
    if runtime.host() != Host::Macos {
        return Err(BuildError::new("app-self is available only on macOS"));
    }
    let tier_environment = Tier::Max.release_environment(runtime.host());
    runtime.total(|| {
        let (app, _) = runtime.phase("[1/1] SELF-USE APP - core + Xcode Release", || {
            build_mac_app(runtime, Configuration::Release, &tier_environment)
        })?;
        // Xcode signs with the team's Apple Development identity, whose designated
        // requirement survives rebuilds, so macOS keeps the Local Network grant.
        verify_app_signature(runtime, &app)?;
        let relative = PathBuf::from("self-use").join(artifact_name(&app)?);
        let destination = runtime.artifact_path(PROJECT_ID, &relative)?;
        let app_processes = vec![
            macos_app_executable(&app),
            macos_app_executable(&destination),
        ];
        ensure_paths_only_contain_allowed_processes(
            runtime,
            &[app.clone(), destination.clone()],
            &app_processes,
            "before publishing the self-use macOS app",
        )?;
        stop_exact_product_processes(runtime, &app_processes, PROJECT_NAME)?;
        ensure_paths_only_contain_allowed_processes(
            runtime,
            &[app.clone(), destination],
            &[],
            "after stopping the old self-use macOS app",
        )?;
        let published = runtime.publish_artifact_directory(PROJECT_ID, &app, &relative)?;
        let installed = runtime.install_macos_app(&published, &[BUNDLE_ID])?;
        // Launch phase: the fresh install must run alone, so clear remaining
        // instances that the build phase deliberately left alive.
        free_app(runtime)?;
        runtime.launch_macos_app(&installed)
    })
}

fn reveal(runtime: &Runtime) -> BuildResult<()> {
    let installers = match runtime.host() {
        Host::Windows => windows_installer_home(runtime),
        Host::Macos => installer_root(runtime)?,
    };
    let tiers = tier_root(runtime)?;
    let selected = if installers.is_dir() {
        installers
    } else if tiers.is_dir() {
        tiers
    } else if runtime.host() == Host::Windows {
        runtime.root().to_path_buf()
    } else {
        artifact_root(runtime)?
    };
    runtime.reveal(&selected)
}

fn info(runtime: &Runtime) -> BuildResult<()> {
    let extra = [
        InfoLine {
            suffix: "test",
            detail: "run the Rust workspace tests and this host's app tests",
        },
        InfoLine {
            suffix: "app-self",
            detail: "macOS: build, install, and launch /Applications/selfEcho.app",
        },
    ];
    print_standard_info(runtime, PROJECT_NAME, &extra);
    println!();
    println!("  selfEcho shells:");
    match runtime.host() {
        Host::Macos => {
            println!("    The Swift Mac app (Dev/apple) through Dev/apple/scripts/build.sh.");
            println!("    dev is a Debug build started with --demo; there is no hot reload.");
            println!("    Installer: the Release app and a .dmg holding it.");
        }
        Host::Windows => {
            println!("    The WPF window and its Rust host (Dev/windows).");
            println!("    Installer: selfEcho_<version>_x64-setup.exe (NSIS, per-user).");
        }
    }
    Ok(())
}

fn doctor(runtime: &Runtime) -> BuildResult<()> {
    runtime.doctor_header(PROJECT_NAME);
    runtime.assert_file("Dev/Cargo.toml", "Rust workspace manifest")?;
    runtime.assert_file("Dev/crates/core/Cargo.toml", "core manifest")?;
    println!(
        "  [ok] cargo:      {}",
        runtime.require_program("cargo")?.display()
    );
    match runtime.host() {
        Host::Macos => {
            runtime.assert_file("Dev/crates/ffi/Cargo.toml", "Swift bindings manifest")?;
            runtime.assert_file("Dev/apple/project.yml", "XcodeGen project spec")?;
            runtime.assert_file("Dev/apple/scripts/build.sh", "Mac build script")?;
            for program in [
                "rustup",
                "zsh",
                "xcodegen",
                "xcodebuild",
                "codesign",
                "hdiutil",
            ] {
                println!(
                    "  [ok] {:<11} {}",
                    format!("{program}:"),
                    runtime.require_program(program)?.display()
                );
            }
        }
        Host::Windows => {
            runtime.assert_file("Dev/windows/native/Glass.xaml", "WPF resources")?;
            runtime.assert_file(
                "Dev/windows/src-tauri/tauri.windows.conf.json",
                "native Windows config",
            )?;
            runtime.assert_file("Dev/windows/package.json", "window package")?;
            runtime.assert_file("Dev/windows/package-lock.json", "window lockfile")?;
            runtime.assert_file("Dev/windows/src-tauri/Cargo.toml", "Tauri manifest")?;
            runtime.assert_file("Dev/windows/src-tauri/tauri.conf.json", "Tauri config")?;
            for program in ["node", "npm", "npx"] {
                println!(
                    "  [ok] {:<11} {}",
                    format!("{program}:"),
                    runtime.require_program(program)?.display()
                );
            }
        }
    }
    println!("selfEcho builder doctor passed.");
    Ok(())
}

fn newest_windows_setup(runtime: &Runtime, directory: &Path) -> BuildResult<PathBuf> {
    runtime
        .newest_entry(directory, "-setup.exe")
        .or_else(|_| runtime.newest_entry(directory, ".exe"))
}

fn artifact_name(path: &Path) -> BuildResult<PathBuf> {
    path.file_name().map(PathBuf::from).ok_or_else(|| {
        BuildError::new(format!(
            "artifact path has no file name: {}",
            path.display()
        ))
    })
}

fn direct_entries_with_suffix(
    directory: &Path,
    suffix: &str,
    expect_directory: bool,
) -> BuildResult<Vec<PathBuf>> {
    let container_metadata = match fs::symlink_metadata(directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(BuildError::new(format!(
                "failed to inspect artifact container {}: {error}",
                directory.display()
            )))
        }
    };
    if !container_metadata.file_type().is_dir() || metadata_is_link_or_reparse(&container_metadata)
    {
        return Err(BuildError::new(format!(
            "artifact container is not a real directory: {}",
            directory.display()
        )));
    }
    let mut matches = Vec::new();
    for entry in fs::read_dir(directory).map_err(|error| {
        BuildError::new(format!(
            "failed to inspect artifacts in {}: {error}",
            directory.display()
        ))
    })? {
        let entry = entry.map_err(|error| {
            BuildError::new(format!(
                "failed to inspect an artifact in {}: {error}",
                directory.display()
            ))
        })?;
        let path = entry.path();
        let matches_suffix = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(suffix));
        if !matches_suffix {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            BuildError::new(format!(
                "failed to inspect artifact {}: {error}",
                path.display()
            ))
        })?;
        let matches_type = !metadata_is_link_or_reparse(&metadata)
            && if expect_directory {
                metadata.file_type().is_dir()
            } else {
                metadata.file_type().is_file()
            };
        if !matches_type {
            return Err(BuildError::new(format!(
                "artifact is not a real {}: {}",
                if expect_directory {
                    "directory"
                } else {
                    "file"
                },
                path.display()
            )));
        }
        matches.push(path);
    }
    matches.sort();
    Ok(matches)
}

fn process_directory_needle(path: &Path) -> String {
    format!("{}{}", path.display(), std::path::MAIN_SEPARATOR)
}

fn process_file_needle(path: &Path) -> String {
    format!("{} ", path.display())
}

fn print_help() {
    println!(
        "selfEcho builder\n\n\
         macOS builds the Swift Mac app (Dev/apple); Windows builds the WPF window and Rust host (Dev/windows).\n\n\
         Commands:\n\
           dev\n\
           build dist|max|release|12|13|23|123|installer\n\
           test\n\
           run dist|max|release\n\
           kill | unlock | clean [build|deep|purge] | doctor | info\n\
           app-self                       macOS only\n\
           reveal\n\n\
         Global flags:\n\
           --dry-run\n\
           --host windows|macos           with --dry-run only"
    );
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use builder_core::Host;

    use super::{
        artifact_name, command_requires_adopted_outputs, command_requires_operation_lock,
        is_selfecho_executable, pinned_environment, process_directory_needle, process_file_needle,
    };

    #[test]
    fn each_windows_tier_keeps_its_own_companion() {
        for stem in [
            "selfEcho",
            "selfEcho-Dist",
            "selfEcho-Max",
            "selfEcho-Release",
        ] {
            let path = std::path::PathBuf::from(format!("tiers/{stem}.exe"));
            let [host, window] = super::windows_pair(&path);
            assert_eq!(host, path);
            assert_eq!(window, Path::new(&format!("tiers/{stem}.Window.exe")));
        }
    }

    #[test]
    fn state_changing_commands_require_the_operation_lock() {
        for action in [
            "dev", "build", "test", "run", "kill", "unlock", "clean", "app-self",
        ] {
            assert!(
                command_requires_operation_lock(&[action.to_owned()]),
                "{action}"
            );
        }
        for action in ["quit", "reveal", "doctor", "info", "help"] {
            assert!(
                !command_requires_operation_lock(&[action.to_owned()]),
                "{action}"
            );
        }
    }

    #[test]
    fn output_touching_commands_adopt_legacy_outputs_first() {
        for (command, adopts) in [
            (&["clean"][..], true),
            (&["clean", "deep"], true),
            (&["clean", "purge"], false),
            (&["build", "dist"], true),
            (&["build", "123"], true),
            (&["build", "installer"], true),
            (&["run", "dist"], true),
            (&["dev"], false),
            (&["run", "dev"], false),
            (&["test"], false),
            (&["kill"], false),
            (&["unlock"], false),
            (&["doctor"], false),
        ] {
            let command = command
                .iter()
                .map(|part| (*part).to_owned())
                .collect::<Vec<_>>();
            assert_eq!(
                command_requires_adopted_outputs(&command),
                adopts,
                "{command:?}"
            );
        }
    }

    #[test]
    fn only_selfecho_executables_count_as_another_copy() {
        for (host, executable, expected) in [
            (
                Host::Macos,
                "/Applications/selfEcho.app/Contents/MacOS/selfEcho",
                true,
            ),
            (
                Host::Macos,
                "/x/selfEcho-Max.app/Contents/MacOS/selfEcho",
                true,
            ),
            (
                Host::Macos,
                "/x/selfEcho.app/Contents/MacOS/SelfEchoHelper",
                false,
            ),
            (
                Host::Windows,
                "C:/Users/u/AppData/Local/selfEcho/selfEcho.exe",
                true,
            ),
            (Host::Windows, "D:/x/selfecho-release.EXE", true),
            (Host::Windows, "D:/x/selfEcho-Old.exe", false),
            (Host::Windows, "D:/x/selfEcho", false),
            (Host::Windows, "D:/x/.exe", false),
        ] {
            assert_eq!(
                is_selfecho_executable(host, Path::new(executable)),
                expected,
                "{executable}"
            );
        }
    }

    #[test]
    fn pinned_variables_replace_ambient_values() {
        let environment = pinned_environment(
            &[
                ("cargo_target_dir".to_owned(), Some("builder".to_owned())),
                (
                    "SELFECHO_BUILD_DIR".to_owned(),
                    Some("elsewhere".to_owned()),
                ),
                ("KEEP".to_owned(), Some("value".to_owned())),
            ],
            &[
                ("CARGO_TARGET_DIR", Path::new("Dev/target")),
                ("SELFECHO_BUILD_DIR", Path::new("Dev/apple/build")),
            ],
        );
        assert_eq!(
            environment,
            [
                ("KEEP".to_owned(), Some("value".to_owned())),
                (
                    "CARGO_TARGET_DIR".to_owned(),
                    Some(Path::new("Dev/target").display().to_string()),
                ),
                (
                    "SELFECHO_BUILD_DIR".to_owned(),
                    Some(Path::new("Dev/apple/build").display().to_string()),
                ),
            ]
        );
    }

    #[test]
    fn artifact_names_are_single_path_components() {
        assert_eq!(
            artifact_name(Path::new("target/release/selfEcho.exe")).unwrap(),
            Path::new("selfEcho.exe")
        );
    }

    #[test]
    fn process_needles_end_at_a_boundary() {
        let directory = process_directory_needle(Path::new("root/target"));
        assert!(directory.ends_with(std::path::MAIN_SEPARATOR));
        assert!(!format!("root/target-old{}app", std::path::MAIN_SEPARATOR).contains(&directory));

        let file = process_file_needle(Path::new("root/selfEcho.exe"));
        assert_eq!(file, "root/selfEcho.exe ");
        assert!(!"root/selfEcho.exe-old ".contains(&file));
    }
}
