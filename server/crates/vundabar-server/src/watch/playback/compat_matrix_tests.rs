use super::*;

fn stream(kind: &str, codec: &str) -> StreamRow {
    StreamRow {
        stream_index: 0,
        kind: kind.to_owned(),
        codec: codec.to_owned(),
        language: Some("eng".to_owned()),
        width: Some(3840),
        height: Some(2160),
        level: Some(150),
        is_default: true,
        bit_depth: Some(10),
        ..StreamRow::default()
    }
}

#[test]
fn truehd_earc_passthrough_vs_phone_eac3_direct_stream() {
    let video = stream("video", "hevc");
    let mut audio = stream("audio", "truehd");
    audio.stream_index = 1;
    audio.channels = Some(8);
    audio.audio_profile = Some("truehd_atmos".to_owned());
    let caps = ServerMediaCaps {
        has_eac3: true,
        has_aac: true,
        ..Default::default()
    };

    // Android TV with eARC TrueHD passthrough -> Direct Play passthrough.
    let tv_req = PlaybackInfoRequest {
        audio_passthrough_codecs: Some(vec!["truehd".to_owned()]),
        max_audio_channels: Some(8),
        ..Default::default()
    };
    let tv = evaluate_compat(&video, Some(&audio), &[&audio], &tv_req, caps);
    assert!(!tv.audio_requires_transcode);
    assert_eq!(tv.pipeline.audio_delivery.as_deref(), Some("passthrough"));

    // Phone/TV without TrueHD passthrough but supporting EAC3 5.1 -> EAC3 6ch 640k.
    let phone_req = PlaybackInfoRequest {
        supported_audio_codecs: Some(vec!["aac".to_owned(), "eac3".to_owned()]),
        max_audio_channels: Some(6),
        ..Default::default()
    };
    let phone = evaluate_compat(&video, Some(&audio), &[&audio], &phone_req, caps);
    assert!(phone.audio_requires_transcode);
    assert_eq!(phone.audio_target.codec, AudioTranscodeCodec::Eac3);
    assert_eq!(phone.audio_target.channels, 6);
    assert_eq!(phone.audio_target.sample_rate, 48_000);
}

#[test]
fn dv_p7_strips_to_hdr10_and_dv_p5_warns_without_libplacebo() {
    let mut v7 = stream("video", "hevc");
    v7.hdr_format = Some("dolby_vision".to_owned());
    v7.dv_profile = Some(7);
    v7.dv_bl_compat_id = Some(6);
    let caps = ServerMediaCaps {
        has_filter_units: true,
        ..Default::default()
    };
    let hdr10_req = PlaybackInfoRequest {
        supported_hdr_formats: Some(vec!["hdr10".to_owned()]),
        ..Default::default()
    };
    let d7 = evaluate_compat(&v7, None, &[], &hdr10_req, caps);
    assert!(!d7.video_requires_transcode);
    assert_eq!(d7.video_compat, VideoCompatAction::StripDoviToHdr10);
    assert_eq!(d7.pipeline.effective_hdr_format.as_deref(), Some("hdr10"));

    let mut v5 = stream("video", "hevc");
    v5.hdr_format = Some("dolby_vision".to_owned());
    v5.dv_profile = Some(5);
    v5.dv_bl_compat_id = Some(0);
    let d5_warn = evaluate_compat(&v5, None, &[], &hdr10_req, caps);
    assert!(d5_warn.pipeline.warning.is_some());

    let placebo_caps = ServerMediaCaps {
        has_libplacebo: true,
        has_vulkan: true,
        has_dri_render_node: true,
        ..Default::default()
    };
    let d5_tm = evaluate_compat(&v5, None, &[], &hdr10_req, placebo_caps);
    assert!(d5_tm.video_requires_transcode);
    assert_eq!(
        d5_tm.video_compat,
        VideoCompatAction::TonemapToSdr(TonemapBackend::VulkanPlacebo)
    );
}

#[test]
fn legacy_request_preserves_hlg_and_dv_fallback() {
    let mut hlg = stream("video", "hevc");
    hlg.hdr_format = Some("hlg".to_owned());
    let req = PlaybackInfoRequest::default();
    let d = evaluate_compat(&hlg, None, &[], &req, ServerMediaCaps::default());
    assert_eq!(d.pipeline.effective_hdr_format.as_deref(), Some("hlg"));
    assert_eq!(d.hls_video_range, Some("HLG"));

    let mut dv81 = stream("video", "hevc");
    dv81.hdr_format = Some("dolby_vision".to_owned());
    dv81.dv_profile = Some(8);
    dv81.dv_bl_compat_id = Some(1);
    let d81 = evaluate_compat(&dv81, None, &[], &req, ServerMediaCaps::default());
    assert_eq!(
        d81.pipeline.effective_hdr_format.as_deref(),
        Some("dolby_vision")
    );
    assert_eq!(d81.pipeline.dv_fallback_format.as_deref(), Some("hdr10"));
    assert_eq!(d81.hls_video_range, Some("PQ"));
}

#[test]
fn resolve_compatible_tonemap_avoids_vaapi_filters_on_sw_or_burn_in() {
    let sw_fallback = resolve_compatible_tonemap(TonemapBackend::Vaapi, None, false, None);
    assert_eq!(sw_fallback, TonemapBackend::Zscale);

    let burn_in_fallback =
        resolve_compatible_tonemap(TonemapBackend::Opencl, Some(HwKind::Vaapi), true, None);
    assert_eq!(burn_in_fallback, TonemapBackend::Zscale);

    let placebo_caps = ServerMediaCaps {
        has_libplacebo: true,
        has_vulkan: true,
        has_dri_render_node: true,
        ..Default::default()
    };
    let placebo_fallback =
        resolve_compatible_tonemap(TonemapBackend::Vaapi, None, true, Some(placebo_caps));
    assert_eq!(placebo_fallback, TonemapBackend::VulkanPlacebo);
}
