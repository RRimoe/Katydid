use super::*;
use crate::hardware::{GpuKind, HardwareInfo};
use crate::manifest::Manifest;
use std::sync::atomic::AtomicU64;

static DIR_SEQ: AtomicU64 = AtomicU64::new(1);

const LIGHT_LLM: &str = "gemma-4-e2b-q4_k_m";
const HIGH_LLM: &str = "qwen3.5-9b-q4_k_m";
const PARAKEET: &str = "parakeet-tdt-0.6b-v3";
const WHISPER_Q5: &str = "whisper-large-v3-turbo-q5_0";
const WHISPER_Q8: &str = "whisper-large-v3-turbo-q8_0";
const TTS: &str = "kokoro-multi-lang-v1_0";

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let p = std::env::temp_dir().join(format!(
            "katydid-worker-test-{tag}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn hw(accel: &str, cores: usize) -> HardwareInfo {
    HardwareInfo {
        os: "linux".into(),
        arch: "x64".into(),
        cpu_cores: cores,
        avx2: true,
        total_ram_mb: 65_536,
        free_ram_mb: 60_000,
        gpu_name: None,
        gpu_kind: if accel == "cuda" { GpuKind::Discrete } else { GpuKind::None },
        total_vram_mb: if accel == "cuda" { 24_576 } else { 0 },
        free_vram_mb: if accel == "cuda" { 20_000 } else { 0 },
        accelerator: accel.into(),
        recommended_profile: "light".into(),
    }
}

fn install_model(mgr: &WorkerManager, manifest: &Manifest, id: &str) {
    let m = manifest.model(id).unwrap();
    if m.extract_dir.is_empty() {
        let p = mgr.model_path(m);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"dummy").unwrap();
    } else {
        let dir = mgr.models_dir().join(&m.extract_dir).join("inner");
        fs::create_dir_all(&dir).unwrap();
        for f in ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"] {
            fs::write(dir.join(f), b"dummy").unwrap();
        }
    }
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn runtime_path(mgr: &WorkerManager, engine: &str, name: &str) -> PathBuf {
    let base = mgr.runtimes_dir().join(engine);
    let pkg = match Manifest::bundled().runtimes.get(engine).map(|r| r.version.clone()) {
        Some(v) if v != "latest" => format!("sherpa-onnx-{v}-linux-x64-shared"),
        _ => "build".to_string(),
    };
    base.join(pkg).join("bin").join(name)
}

fn install_voice(mgr: &WorkerManager, manifest: &Manifest, profile: &crate::manifest::HardwareProfile) {
    let mut ids = vec![profile.tts_model.clone()];
    ids.extend(profile.tts_extra_models.iter().cloned());
    for id in ids {
        let m = manifest.model(&id).unwrap();
        let dir = mgr.models_dir().join(&m.extract_dir).join("pkg");
        fs::create_dir_all(dir.join("espeak-ng-data")).unwrap();
        for f in ["model.onnx", "voices.bin", "tokens.txt"] {
            fs::write(dir.join(f), b"x").unwrap();
        }
    }
    let bin = runtime_path(mgr, "kokoro", &exe("sherpa-onnx-offline-tts"));
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(bin, b"x").unwrap();
}

#[test]
fn model_installed_reflects_files_on_disk() {
    let tmp = TempDir::new("installed");
    let mgr = WorkerManager::new(tmp.0.clone());
    let manifest = Manifest::bundled();

    let llm = manifest.model(LIGHT_LLM).unwrap();
    assert!(!mgr.model_installed(llm));
    fs::create_dir_all(mgr.models_dir()).unwrap();
    fs::write(mgr.model_path(llm), b"").unwrap();
    assert!(!mgr.model_installed(llm), "an empty file is not an installed model");
    fs::write(mgr.model_path(llm), b"x").unwrap();
    assert!(mgr.model_installed(llm));

    let parakeet = manifest.model(PARAKEET).unwrap();
    let dir = mgr.models_dir().join(&parakeet.extract_dir).join("nested");
    fs::create_dir_all(&dir).unwrap();
    assert!(!mgr.model_installed(parakeet));
    fs::write(dir.join("tokens.txt"), b"x").unwrap();
    assert!(!mgr.model_installed(parakeet), "tokens without an encoder is incomplete");
    fs::write(dir.join("Encoder.int8.onnx"), b"x").unwrap();
    assert!(mgr.model_installed(parakeet));
}

#[test]
fn profile_ready_needs_llm_and_any_stt() {
    let tmp = TempDir::new("ready");
    let mgr = WorkerManager::new(tmp.0.clone());
    let manifest = Manifest::bundled();
    let light = manifest.profile("light").unwrap();

    assert!(!mgr.profile_ready(light, &manifest));
    install_model(&mgr, &manifest, WHISPER_Q5);
    assert!(!mgr.profile_ready(light, &manifest), "STT fallback alone is not enough");
    install_model(&mgr, &manifest, LIGHT_LLM);
    assert!(!mgr.profile_ready(light, &manifest), "LLM + STT without the voice is not ready");
    install_voice(&mgr, &manifest, light);
    assert!(mgr.profile_ready(light, &manifest), "LLM + STT fallback + voice is ready");

    let tmp2 = TempDir::new("ready2");
    let mgr2 = WorkerManager::new(tmp2.0.clone());
    install_model(&mgr2, &manifest, LIGHT_LLM);
    install_model(&mgr2, &manifest, PARAKEET);
    install_voice(&mgr2, &manifest, light);
    assert!(mgr2.profile_ready(light, &manifest));
    let high = manifest.profile("high").unwrap();
    assert!(!mgr2.profile_ready(high, &manifest));
}

#[test]
fn runtime_binary_finds_primary_then_fallback() {
    let tmp = TempDir::new("runtime");
    let mgr = WorkerManager::new(tmp.0.clone());
    let manifest = Manifest::bundled();
    let (primary, fallback) = if cfg!(target_os = "windows") {
        ("whisper-server.exe", "whisper-cli.exe")
    } else {
        ("whisper-server", "whisper-cli")
    };

    assert!(mgr.runtime_binary("whisper.cpp", &manifest).is_none());
    assert!(mgr.runtime_binary("no-such-engine", &manifest).is_none());

    let cli = runtime_path(&mgr, "whisper.cpp", fallback);
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(&cli, b"x").unwrap();
    assert_eq!(mgr.runtime_binary("whisper.cpp", &manifest), Some((cli.clone(), true)));

    let server = runtime_path(&mgr, "whisper.cpp", primary);
    fs::write(&server, b"x").unwrap();
    assert_eq!(mgr.runtime_binary("whisper.cpp", &manifest), Some((server, false)));

    let llama = if cfg!(target_os = "windows") { "llama-server.exe" } else { "llama-server" };
    let llama_path = runtime_path(&mgr, "llama.cpp", llama);
    fs::create_dir_all(llama_path.parent().unwrap()).unwrap();
    fs::write(&llama_path, b"x").unwrap();
    assert_eq!(mgr.runtime_binary("llama.cpp", &manifest), Some((llama_path, false)));
}

#[test]
fn pinned_runtime_without_a_version_folder_is_found() {
    let tmp = TempDir::new("flat");
    let mgr = WorkerManager::new(tmp.0.clone());
    let manifest = Manifest::bundled();
    for engine in ["llama.cpp", "whisper.cpp", "parakeet", "kokoro"] {
        let rt = &manifest.runtimes[engine];
        let dir = crate::server::runtime_extract_dir(&mgr.runtimes_dir(), engine, &rt.version);
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join(if cfg!(target_os = "windows") { &rt.binary_windows } else { &rt.binary_unix });
        fs::write(&bin, b"x").unwrap();
        assert_eq!(mgr.runtime_binary(engine, &manifest), Some((bin, false)), "{engine}");
    }
}

#[test]
fn an_engine_without_gpu_files_is_noticed_and_then_replaced() {
    let tmp = TempDir::new("engine");
    let mgr = WorkerManager::new(tmp.0.clone());
    let manifest = Manifest::bundled();
    let version = &manifest.runtimes["llama.cpp"].version;
    let root = mgr.runtimes_dir().join("llama.cpp");
    let put = |dir: &str, gpu: bool| {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join(exe("llama-server")), b"x").unwrap();
        if gpu {
            fs::write(root.join(dir).join(GPU_ENGINE), b"x").unwrap();
        }
    };
    assert!(!mgr.lacks_gpu_engine(&manifest, &hw("cuda", 4)), "nothing installed: the profile download brings it");
    put(version, false);
    assert!(mgr.lacks_gpu_engine(&manifest, &hw("cuda", 4)));
    assert!(!mgr.lacks_gpu_engine(&manifest, &hw("cpu-avx2", 4)));
    mgr.drop_replaced_engine(&manifest);
    assert!(root.join(version).exists(), "the only engine is never removed");

    put(&format!("{version}-gpu"), true);
    assert!(!mgr.lacks_gpu_engine(&manifest, &hw("cuda", 4)));
    let (binary, _) = mgr.runtime_binary("llama.cpp", &manifest).unwrap();
    assert!(binary.starts_with(root.join(format!("{version}-gpu"))));
    mgr.drop_replaced_engine(&manifest);
    assert!(!root.join(version).exists() && binary.exists());
}

#[test]
fn a_small_card_keeps_a_small_reserve() {
    let mut small = hw("cuda", 4);
    small.total_vram_mb = 2048;
    assert!(llama_device_args(true, &small).ends_with(&["-fitt".to_string(), "204".to_string()]));
    assert_eq!(llama_device_args(false, &small), ["-ngl", "0", "-dev", "none"]);
}

#[test]
fn load_profile_errors_when_files_are_missing() {
    let tmp = TempDir::new("missing");
    let mut mgr = WorkerManager::new(tmp.0.clone());
    let manifest = Manifest::bundled();
    let hw = hw("cpu-avx2", 4);

    let err = mgr.load_profile("light", &manifest, &hw).unwrap_err();
    assert!(err.contains("STT"), "{err}");

    install_model(&mgr, &manifest, PARAKEET);
    let err = mgr.load_profile("light", &manifest, &hw).unwrap_err();
    assert!(err.contains("LLM"), "{err}");

    install_model(&mgr, &manifest, LIGHT_LLM);
    let err = mgr.load_profile("light", &manifest, &hw).unwrap_err();
    assert!(err.contains("llama-server"), "{err}");

    let llama = runtime_path(&mgr, "llama.cpp", &exe("llama-server"));
    fs::create_dir_all(llama.parent().unwrap()).unwrap();
    fs::write(&llama, b"x").unwrap();
    let err = mgr.load_profile("light", &manifest, &hw).unwrap_err();
    assert!(err.contains("sherpa-onnx-offline"), "{err}");

    assert!(mgr.llm.is_none() && mgr.stt.is_none() && mgr.loaded_profile.is_none());
}

#[test]
fn parakeet_uses_at_most_four_threads_on_many_cores() {
    assert_eq!(stt_threads("parakeet", 32), 4);
    assert_eq!(stt_threads("parakeet", 8), 4);
    assert_eq!(stt_threads("parakeet", 2), 2);
    assert_eq!(stt_threads("whisper", 32), 8);
    assert_eq!(stt_threads("whisper", 4), 2);
}

#[cfg(unix)]
mod fake_runtimes {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const SERVER_PY: &str = r#"
import sys, http.server
args = sys.argv[1:]
port = int(args[args.index('--port') + 1])
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header('Content-Length', '2')
        self.end_headers()
        self.wfile.write(b'ok')
    def log_message(self, *a):
        pass
http.server.HTTPServer(('127.0.0.1', port), H).serve_forever()
"#;

    fn python_available() -> bool {
        Command::new("python3")
            .arg("-c")
            .arg("import http.server")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn write_script(path: &Path, body: &str, mode: u32) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn fake_server(mgr: &WorkerManager, engine: &str, name: &str) -> PathBuf {
        let path = runtime_path(mgr, engine, name);
        let argv = mgr.data_dir.join(format!("{name}.argv"));
        let py = mgr.data_dir.join("fake_server.py");
        fs::write(&py, SERVER_PY).unwrap();
        let body = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexec python3 '{}' \"$@\"\n",
            argv.display(),
            py.display()
        );
        write_script(&path, &body, 0o755);
        argv
    }

    fn read_argv(path: &Path) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(text) = fs::read_to_string(path) {
                if !text.is_empty() {
                    return text.lines().map(|l| l.to_string()).collect();
                }
            }
            assert!(Instant::now() < deadline, "argv never written: {}", path.display());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn arg_after(argv: &[String], flag: &str) -> String {
        let i = argv.iter().position(|a| a == flag).unwrap_or_else(|| panic!("{flag} missing in {argv:?}"));
        argv[i + 1].clone()
    }

    fn pid_alive(pid: u32) -> bool {
        Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn whisper_server_pid(mgr: &WorkerManager) -> (u32, u16) {
        match mgr.stt.as_ref().unwrap() {
            SttBackend::WhisperServer(w) => (w.child.id(), w.port),
            _ => panic!("expected whisper-server backend"),
        }
    }

    fn whisper_setup(tag: &str) -> Option<(TempDir, WorkerManager, Manifest, PathBuf, PathBuf)> {
        if !python_available() {
            eprintln!("python3 not available, skipping");
            return None;
        }
        let tmp = TempDir::new(tag);
        let mgr = WorkerManager::new(tmp.0.clone());
        let manifest = Manifest::bundled();
        install_model(&mgr, &manifest, LIGHT_LLM);
        install_model(&mgr, &manifest, WHISPER_Q5);
        let llama_argv = fake_server(&mgr, "llama.cpp", "llama-server");
        let whisper_argv = fake_server(&mgr, "whisper.cpp", "whisper-server");
        Some((tmp, mgr, manifest, llama_argv, whisper_argv))
    }

    #[test]
    fn load_profile_starts_both_servers_and_unload_kills_them() {
        let Some((_tmp, mut mgr, manifest, llama_argv, whisper_argv)) = whisper_setup("cycle") else {
            return;
        };
        let hw = hw("cpu-avx2", 6);

        let guard = mgr.load_profile("light", &manifest, &hw).unwrap();
        assert_eq!(guard.effective_profile, "light");
        assert_eq!(mgr.loaded_profile.as_deref(), Some("light"));
        assert_eq!(mgr.last_guard.as_ref().unwrap().effective_profile, "light");

        let llm = mgr.llm.as_ref().unwrap();
        assert_eq!(llm.model_id, LIGHT_LLM);
        let (llm_pid, llm_port) = (llm.child.id(), llm.port);
        let (stt_pid, stt_port) = whisper_server_pid(&mgr);
        assert_eq!(mgr.stt.as_ref().unwrap().model_id(), WHISPER_Q5);
        assert_ne!(llm_port, stt_port);

        let la = read_argv(&llama_argv);
        let llm_model = mgr.model_path(manifest.model(LIGHT_LLM).unwrap());
        assert_eq!(arg_after(&la, "-m"), llm_model.display().to_string());
        assert_eq!(arg_after(&la, "--host"), "127.0.0.1");
        assert_eq!(arg_after(&la, "--port"), llm_port.to_string());
        assert_eq!(arg_after(&la, "-c"), "8192");
        assert_eq!(arg_after(&la, "-t"), "3");
        assert_eq!(arg_after(&la, "-ngl"), "0");
        assert!(la.contains(&"-fa".to_string()), "{la:?}");

        let wa = read_argv(&whisper_argv);
        let stt_model = mgr.model_path(manifest.model(WHISPER_Q5).unwrap());
        assert_eq!(arg_after(&wa, "-m"), stt_model.display().to_string());
        assert_eq!(arg_after(&wa, "--host"), "127.0.0.1");
        assert_eq!(arg_after(&wa, "--port"), stt_port.to_string());
        assert_eq!(arg_after(&wa, "-t"), "3");

        assert!(pid_alive(llm_pid) && pid_alive(stt_pid));

        let again = mgr.load_profile("light", &manifest, &hw).unwrap();
        assert_eq!(again.effective_profile, "light");
        assert_eq!(mgr.llm.as_ref().unwrap().child.id(), llm_pid, "same profile is not restarted");
        assert_eq!(whisper_server_pid(&mgr).0, stt_pid);

        assert!(mgr.unload());
        assert!(mgr.llm.is_none() && mgr.stt.is_none() && mgr.loaded_profile.is_none());
        assert!(!pid_alive(llm_pid), "llama-server still running");
        assert!(!pid_alive(stt_pid), "whisper-server still running");
        assert!(!mgr.unload(), "a second unload has nothing to release");
    }

    #[test]
    fn load_profile_resolves_kokoro_and_unload_clears_it() {
        let Some((_tmp, mut mgr, manifest, _, _)) = whisper_setup("tts") else {
            return;
        };
        let hw = hw("cpu-avx2", 8);
        mgr.load_profile("light", &manifest, &hw).unwrap();
        assert!(mgr.tts.is_none(), "no voice without Kokoro on disk");
        assert!(!mgr.tts_ready(&manifest));
        mgr.unload();

        let kokoro = manifest.model(TTS).unwrap();
        let dir = mgr.models_dir().join(&kokoro.extract_dir).join("pkg");
        fs::create_dir_all(dir.join("espeak-ng-data")).unwrap();
        fs::create_dir_all(dir.join("dict")).unwrap();
        for f in ["model.onnx", "voices.bin", "tokens.txt", "lexicon-us-en.txt", "lexicon-zh.txt"] {
            fs::write(dir.join(f), b"x").unwrap();
        }
        assert!(mgr.model_installed(kokoro));
        let tts_bin = runtime_path(&mgr, "parakeet", "sherpa-onnx-offline-tts");
        write_script(&tts_bin, "#!/bin/sh\nexit 0\n", 0o755);
        assert!(mgr.tts_ready(&manifest), "kokoro binary is also found in the parakeet runtime");

        mgr.load_profile("light", &manifest, &hw).unwrap();
        let tts = mgr.tts.as_ref().expect("tts resolved on load");
        assert_eq!(tts.binary, tts_bin);
        assert_eq!(tts.model_id, TTS);
        assert!(tts.model.ends_with("model.onnx"));
        assert!(tts.voices.ends_with("voices.bin"));
        assert!(tts.data_dir.ends_with("espeak-ng-data"));
        assert!(tts.dict_dir.as_ref().unwrap().ends_with("dict"));
        assert_eq!(tts.lexicons.len(), 2);
        assert_eq!(tts.threads, 4);

        assert!(mgr.unload());
        assert!(mgr.tts.is_none());
    }

    #[test]
    fn gpu_profile_passes_gpu_layers_and_context() {
        let Some((_tmp, mut mgr, manifest, llama_argv, _)) = whisper_setup("gpu") else {
            return;
        };
        install_model(&mgr, &manifest, HIGH_LLM);
        install_model(&mgr, &manifest, WHISPER_Q8);
        add_gpu_engine(&mgr);
        let hw = hw("cuda", 1);

        let guard = mgr.load_profile("high", &manifest, &hw).unwrap();
        assert_eq!(guard.effective_profile, "high");
        assert!(!guard.downgraded);
        assert_eq!(mgr.stt.as_ref().unwrap().model_id(), WHISPER_Q8);

        let la = read_argv(&llama_argv);
        assert_eq!(arg_after(&la, "-c"), "8192");
        assert_eq!(arg_after(&la, "-ngl"), "auto");
        assert_eq!(arg_after(&la, "-fitt"), "1024");
        assert!(mgr.llm_on_gpu);
        assert_eq!(arg_after(&la, "-t"), "2", "threads are at least 2");
        assert!(la.contains(&"-fa".to_string()));
        assert!(arg_after(&la, "-m").ends_with("Qwen3.5-9B-Q4_K_M.gguf"));
        mgr.unload();
    }

    fn add_gpu_engine(mgr: &WorkerManager) {
        fs::write(runtime_path(mgr, "llama.cpp", "llama-server").with_file_name(GPU_ENGINE), b"x").unwrap();
    }

    #[test]
    fn a_card_that_cannot_load_the_model_leaves_it_to_the_cpu() {
        let Some((_tmp, mut mgr, manifest, llama_argv, _)) = whisper_setup("nogpu") else {
            return;
        };
        add_gpu_engine(&mgr);
        let llama = runtime_path(&mgr, "llama.cpp", "llama-server");
        let works = fs::read_to_string(&llama).unwrap();
        write_script(&llama, &works.replacen("#!/bin/sh\n", "#!/bin/sh\ncase \"$*\" in *auto*) exit 1;; esac\n", 1), 0o755);
        mgr.load_profile("light", &manifest, &hw("cuda", 4)).unwrap();
        assert!(!mgr.llm_on_gpu && !mgr.gpu_failed);
        let la = read_argv(&llama_argv);
        assert_eq!((arg_after(&la, "-ngl").as_str(), arg_after(&la, "-dev").as_str()), ("0", "none"));
        mgr.unload();
    }

    #[test]
    fn a_crash_on_the_gpu_moves_the_next_load_to_the_cpu() {
        let Some((_tmp, mut mgr, manifest, _, _)) = whisper_setup("crash") else {
            return;
        };
        add_gpu_engine(&mgr);
        let hw = hw("vulkan", 4);
        mgr.load_profile("light", &manifest, &hw).unwrap();
        assert!(mgr.llm_on_gpu);
        let llm = mgr.llm.as_mut().unwrap();
        llm.child.kill().unwrap();
        llm.child.wait().unwrap();
        mgr.load_profile("light", &manifest, &hw).unwrap();
        assert!(mgr.gpu_failed && !mgr.llm_on_gpu);
        mgr.unload();
    }

    #[test]
    fn switching_profile_stops_the_previous_workers() {
        let Some((_tmp, mut mgr, manifest, _, _)) = whisper_setup("switch") else {
            return;
        };
        install_model(&mgr, &manifest, HIGH_LLM);
        let hw = hw("cuda", 4);

        mgr.load_profile("light", &manifest, &hw).unwrap();
        let old_llm = mgr.llm.as_ref().unwrap().child.id();
        let (old_stt, _) = whisper_server_pid(&mgr);

        let guard = mgr.load_profile("high", &manifest, &hw).unwrap();
        assert_eq!(guard.effective_profile, "high");
        assert_eq!(mgr.stt.as_ref().unwrap().model_id(), WHISPER_Q5, "q8 missing, q5 fallback used");
        assert!(!pid_alive(old_llm) && !pid_alive(old_stt));
        assert_eq!(mgr.llm.as_ref().unwrap().model_id, HIGH_LLM);
        mgr.unload();
    }

    #[test]
    fn dropping_the_manager_kills_workers() {
        let Some((_tmp, mut mgr, manifest, _, _)) = whisper_setup("drop") else {
            return;
        };
        mgr.load_profile("light", &manifest, &hw("cpu-avx2", 4)).unwrap();
        let llm_pid = mgr.llm.as_ref().unwrap().child.id();
        let (stt_pid, _) = whisper_server_pid(&mgr);
        drop(mgr);
        assert!(!pid_alive(llm_pid) && !pid_alive(stt_pid));
    }

    #[test]
    fn parakeet_and_whisper_cli_backends_spawn_only_llama() {
        if !python_available() {
            return;
        }
        let tmp = TempDir::new("parakeet");
        let mut mgr = WorkerManager::new(tmp.0.clone());
        let manifest = Manifest::bundled();
        install_model(&mgr, &manifest, LIGHT_LLM);
        install_model(&mgr, &manifest, PARAKEET);
        fake_server(&mgr, "llama.cpp", "llama-server");
        let sherpa = runtime_path(&mgr, "parakeet", "sherpa-onnx-offline");
        write_script(&sherpa, "#!/bin/sh\nexit 0\n", 0o755);

        mgr.load_profile("light", &manifest, &hw("cpu-avx2", 8)).unwrap();
        match mgr.stt.as_ref().unwrap() {
            SttBackend::Parakeet { binary, encoder, decoder, joiner, tokens, model_id, threads } => {
                assert_eq!(binary, &sherpa);
                assert!(encoder.ends_with("encoder.int8.onnx"));
                assert!(decoder.ends_with("decoder.int8.onnx"));
                assert!(joiner.ends_with("joiner.int8.onnx"));
                assert!(tokens.ends_with("tokens.txt"));
                assert_eq!(model_id, PARAKEET);
                assert_eq!(*threads, 4);
            }
            _ => panic!("expected parakeet backend"),
        }
        mgr.unload();

        let tmp2 = TempDir::new("cli");
        let mut mgr2 = WorkerManager::new(tmp2.0.clone());
        install_model(&mgr2, &manifest, LIGHT_LLM);
        install_model(&mgr2, &manifest, WHISPER_Q5);
        fake_server(&mgr2, "llama.cpp", "llama-server");
        let cli = runtime_path(&mgr2, "whisper.cpp", "whisper-cli");
        write_script(&cli, "#!/bin/sh\nexit 0\n", 0o755);
        mgr2.load_profile("light", &manifest, &hw("cpu-avx2", 2)).unwrap();
        match mgr2.stt.as_ref().unwrap() {
            SttBackend::WhisperCli { binary, model, threads, .. } => {
                assert_eq!(binary, &cli);
                assert_eq!(model, &mgr2.model_path(manifest.model(WHISPER_Q5).unwrap()));
                assert_eq!(*threads, 2);
            }
            _ => panic!("expected whisper-cli backend"),
        }
        mgr2.unload();
    }

    #[test]
    fn unstartable_llama_errors_and_stops_whisper() {
        let Some((_tmp, mut mgr, manifest, _, whisper_argv)) = whisper_setup("noexec") else {
            return;
        };
        let llama = runtime_path(&mgr, "llama.cpp", &exe("llama-server"));
        fs::set_permissions(&llama, fs::Permissions::from_mode(0o644)).unwrap();

        let started = Instant::now();
        let err = mgr.load_profile("light", &manifest, &hw("cpu-avx2", 4)).unwrap_err();
        assert!(err.contains("llama-server"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(mgr.llm.is_none() && mgr.stt.is_none() && mgr.loaded_profile.is_none());

        let marker = mgr.data_dir.display().to_string();
        let ps = Command::new("ps").args(["-eo", "pid,args"]).output();
        if let Ok(ps) = ps {
            let listing = String::from_utf8_lossy(&ps.stdout);
            let leftovers: Vec<&str> = listing.lines().filter(|l| l.contains(&marker)).collect();
            assert!(leftovers.is_empty(), "whisper-server left running: {leftovers:?}");
        }
        if let Ok(text) = fs::read_to_string(&whisper_argv) {
            let wa: Vec<String> = text.lines().map(|l| l.to_string()).collect();
            if let Ok(port) = arg_after(&wa, "--port").parse::<u16>() {
                assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
            }
        }
    }

    #[test]
    fn crashing_llama_errors_instead_of_hanging() {
        let Some((_tmp, mut mgr, manifest, _, _)) = whisper_setup("crash") else {
            return;
        };
        let llama = runtime_path(&mgr, "llama.cpp", &exe("llama-server"));
        write_script(&llama, "#!/bin/sh\nexit 1\n", 0o755);

        let started = Instant::now();
        let err = mgr.load_profile("light", &manifest, &hw("cpu-avx2", 4)).unwrap_err();
        assert!(err.contains("llama-server non pronto"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(mgr.llm.is_none() && mgr.stt.is_none() && mgr.loaded_profile.is_none());
    }
}
