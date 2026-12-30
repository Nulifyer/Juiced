use super::*;

fn parse(body: Value) -> Result<VideoRequest, ApiError> {
    VideoRequest::parse(&serde_json::to_vec(&body).unwrap())
}

fn context(principal: &'static str) -> RequestContext {
    RequestContext {
        principal,
        role: crate::auth::Role::Inference,
        credential_epoch: principal.into(),
        key_name: None,
    }
}

const PNG: &str = "iVBORw0KGgoAAAANSUhEUg==";

#[test]
fn requests_reach_both_engines_in_their_own_fields() {
    let request = parse(
        json!({"model": "m", "prompt": "a fox", "size": "832x480", "seconds": "2",
        "fps": 24, "steps": 4, "cfg_scale": 1, "seed": 7, "negative_prompt": "blur",
        "input_reference": {"image_url": format!("data:image/png;base64,{PNG}")}}),
    )
    .unwrap();
    assert_eq!(
        request.sd_cpp(),
        json!({"prompt": "a fox", "video_frames": 48, "fps": 24, "seed": 7, "width": 832,
            "height": 480, "negative_prompt": "blur", "init_image": PNG,
            "sample_params": {"sample_steps": 4, "guidance": {"txt_cfg": 1.0}}})
    );
    assert_eq!(
        request.thenoise(),
        json!({"prompt": "a fox", "output_format": "webm", "duration": 2.0, "fps": 24, "seed": 7,
            "width": 832, "height": 480, "negative_prompt": "blur", "image": PNG, "steps": 4,
            "guidance_scale": 1.0})
    );
    let bare = parse(json!({"model": "m", "prompt": "a fox"})).unwrap();
    assert_eq!(
        bare.sd_cpp(),
        json!({"prompt": "a fox", "video_frames": 33, "fps": 16, "seed": -1})
    );
    assert_eq!(
        bare.thenoise(),
        json!({"prompt": "a fox", "output_format": "webm"}),
        "TheNoise fills in the model's own defaults"
    );
}

#[test]
fn requests_an_engine_could_not_take_are_refused() {
    for (field, value) in [
        ("size", json!("832")),
        ("size", json!("833x480")),
        ("seconds", json!("0")),
        ("seconds", json!("long")),
        ("seconds", json!(61)),
        ("video_frames", json!(1001)),
        ("output_format", json!("gif")),
        ("input_reference", json!("https://example.com/a.png")),
        ("input_reference", json!("bm90IGFuIGltYWdl")),
        ("input_reference", json!({"file_id": "file_1"})),
        ("prompt", json!("  ")),
    ] {
        let mut body = json!({"model": "m", "prompt": "x"});
        body[field] = value.clone();
        let error = parse(body).unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST, "{field}: {value}");
    }
    assert!(parse(json!({"model": "m", "prompt": "x", "seconds": 60, "fps": 60})).is_err());
    assert_eq!(
        parse(json!({"model": "m", "prompt": "x", "quality": "hd"}))
            .unwrap_err()
            .code,
        "unsupported_parameter"
    );
}

#[test]
fn engine_job_replies_read_into_one_shape() {
    let native = sd_cpp_report(&json!({"status": "generating",
        "progress": {"stage": "sampling", "completed": 1, "total": 4, "unit": "steps"}}));
    assert_eq!(native.state, Some(Status::InProgress));
    assert_eq!(native.percent, Some(25));
    let loading = sd_cpp_report(&json!({"status": "generating",
        "progress": {"stage": "loading", "completed": 900, "total": 1000, "unit": "bytes"}}));
    assert_eq!(loading.percent, None, "loading isn't rendering progress");
    let noise = thenoise_report(&json!({"status": "running",
        "progress": {"stage": "sampling", "step": 4, "of": 4},
        "resolved": {"width": 704, "height": 480, "frames": 49, "fps": 24}}));
    assert_eq!(noise.percent, Some(99), "decoding still follows");
    assert_eq!(noise.facts.size, Some((704, 480)));
    assert_eq!(sd_cpp_report(&json!({"status": "paused"})).state, None);
}

fn job(jobs: &VideoJobs, principal: &'static str) -> Arc<Job> {
    let request = parse(json!({"model": "m", "prompt": "x"})).unwrap();
    jobs.submit(request, &context(principal)).unwrap()
}

#[test]
fn jobs_are_bounded_and_private_to_their_key() {
    let jobs = VideoJobs::default();
    let first = job(&jobs, "client");
    assert!(jobs.find(&first.id, &context("client")).is_ok());
    assert_eq!(
        jobs.find(&first.id, &context("other")).err().unwrap().code,
        "video_not_found"
    );
    for _ in 1..MAX_ACTIVE {
        job(&jobs, "client");
    }
    let request = parse(json!({"model": "m", "prompt": "x"})).unwrap();
    assert_eq!(
        jobs.submit(request, &context("client")).err().unwrap().code,
        "video_queue_full"
    );
    first.finish(Err(Failure::Canceled));
    job(&jobs, "client");

    let jobs = VideoJobs::default();
    let clip = || {
        Ok((
            Container::Webm,
            Bytes::from(vec![0u8; MAX_STORED_BYTES / 2]),
        ))
    };
    let kept: Vec<_> = (0..3)
        .map(|_| {
            let job = job(&jobs, "client");
            job.finish(clip());
            job
        })
        .collect();
    assert!(
        jobs.find(&kept[0].id, &context("client")).is_err(),
        "the oldest clip makes room"
    );
    assert!(jobs.find(&kept[2].id, &context("client")).is_ok());
}
