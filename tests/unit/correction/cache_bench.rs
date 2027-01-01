fn reused_tokens(total: u64, evaluated: u64) -> Option<u64> {
    total.checked_sub(evaluated)
}

#[test]
fn cache_metrics_reject_inconsistent_counts() {
    assert_eq!(reused_tokens(375, 76), Some(299));
    assert_eq!(reused_tokens(3, 4), None);
}

use std::{env, fs, path::PathBuf, sync::atomic::AtomicBool, time::Instant};

use serde_json::Value;

use super::{
    EngineMode, EngineTimeouts,
    llama_server::LlamaServer,
    prompt_cache::{CacheIoBudget, SLOT_FILENAME},
    prompt_for,
    protocol::{CHAT_ENDPOINT, SlotAction, decode_correction, encode_correction},
};
use crate::i18n::Language;

const CASES: [(&str, &str); 2] = [
    (
        "Le chat dort sur le canappé.",
        "Le chat dort sur le canapé.",
    ),
    (
        "Les enfants joues dans le jardin.",
        "Les enfants jouent dans le jardin.",
    ),
];

fn input_path(name: &str) -> PathBuf {
    let path = env::var_os(name).unwrap_or_else(|| panic!("Set {name} to a local file"));
    let path = PathBuf::from(path);
    assert!(
        path.is_absolute() && path.is_file(),
        "{name} must be an absolute local file"
    );
    path
}

#[ignore = "requires local CORRECTE_BENCH_MODEL and CORRECTE_BENCH_ENGINE files"]
#[test]
fn benchmark_prompt_cache() {
    const SAMPLES: usize = 20;
    let model = input_path("CORRECTE_BENCH_MODEL");
    let engine = input_path("CORRECTE_BENCH_ENGINE");
    let timeouts = EngineTimeouts::default();
    let cancelled = AtomicBool::new(false);
    let prompt = prompt_for(Language::French);

    let start = |scenario, persistence| {
        let start = Instant::now();
        let mut server =
            LlamaServer::start_with_persistence(&model, &engine, EngineMode::Auto, persistence)
                .unwrap();
        let launch = start.elapsed().as_secs_f64() * 1_000.0;
        server
            .wait_until_ready(timeouts.startup, &cancelled)
            .unwrap();
        println!(
            "startup,{scenario},{launch:.3},{:.3}",
            start.elapsed().as_secs_f64() * 1_000.0
        );
        (server, start)
    };

    let correct = |server: &mut LlamaServer, scenario, case, launched_at: Instant| {
        let (input, expected) = CASES[case];
        let request = Instant::now();
        let response = server
            .post(
                CHAT_ENDPOINT,
                encode_correction(prompt, input),
                timeouts.request,
                &cancelled,
            )
            .unwrap();
        let wall = request.elapsed().as_secs_f64() * 1_000.0;
        let metrics: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(decode_correction(response).unwrap().trim(), expected);
        let timings = &metrics["timings"];
        let total = metrics["usage"]["prompt_tokens"].as_u64();
        let evaluated = timings["prompt_n"].as_u64();
        let reused = total
            .zip(evaluated)
            .and_then(|(total, evaluated)| reused_tokens(total, evaluated));
        let prompt_ms = timings["prompt_ms"].as_f64();
        let generation_ms = timings["predicted_ms"].as_f64();
        println!(
            "correction,{scenario},{case},{:.3},{wall:.3},{total:?},{evaluated:?},{reused:?},{prompt_ms:?},{generation_ms:?}",
            request.duration_since(launched_at).as_secs_f64() * 1_000.0,
        );
        assert!(
            reused.is_some(),
            "engine did not report consistent prompt token metrics"
        );
        evaluated.unwrap()
    };

    for sample in 0..SAMPLES {
        let case = sample / 2 % CASES.len();
        let cold = || {
            let (mut server, start) = start("cold", false);
            let evaluated = correct(&mut server, "cold", case, start);
            correct(&mut server, "warm", 1 - case, start);
            evaluated
        };
        let restored = || {
            let temporary = tempfile::tempdir().unwrap();
            let cache_root = temporary.path().join("cache");
            let (mut seed, _) = start(if sample == 0 { "first_load" } else { "create" }, true);
            let created = Instant::now();
            assert!(
                seed.prompt_cache_launch.is_some(),
                "engine launch did not enable persistence"
            );
            let private_root = cache_root.clone();
            seed.resolve_cache_root = Some(Box::new(move || private_root));
            seed.prepare_prompt_cache(prompt, created + timeouts.request, &cancelled)
                .unwrap();
            println!("creation,{:.3}", created.elapsed().as_secs_f64() * 1_000.0);
            assert!(
                fs::read_dir(&cache_root)
                    .unwrap()
                    .any(|entry| { entry.unwrap().path().join(SLOT_FILENAME).is_file() }),
                "dummy warmup must publish a slot"
            );
            drop(seed);

            let (mut server, start) = start("restore", true);
            let read = Instant::now();
            let cache = server
                .prompt_cache_launch
                .take()
                .unwrap()
                .open_in_directory(&cache_root, prompt)
                .unwrap();
            assert!(
                cache.prepare_restore(CacheIoBudget {
                    deadline: read + timeouts.request,
                    cancelled: &cancelled,
                }),
                "published slot must pass validation"
            );
            let restore = Instant::now();
            let tokens = server
                .exchange_slot(SlotAction::Restore, timeouts.request, &cancelled)
                .unwrap();
            println!(
                "restore,{:.3},{:.3},{tokens}",
                (restore - read).as_secs_f64() * 1_000.0,
                restore.elapsed().as_secs_f64() * 1_000.0
            );
            drop(cache);
            correct(&mut server, "restore", case, start)
        };
        let (cold, restored) = if sample % 2 == 1 {
            (cold(), restored())
        } else {
            let restored = restored();
            (cold(), restored)
        };
        assert!(
            restored < cold,
            "slot restoration must reduce prompt evaluation"
        );
    }
}
