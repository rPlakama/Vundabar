package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.os.Build
import android.view.Display
import android.view.WindowManager

/**
 * Hardware/OS media capability snapshot probed from Android's `MediaCodecList`,
 * `Display.HdrCapabilities`, and active `AudioManager` outputs.
 *
 * Separates local software/hardware decoding from HDMI/ARC/eARC bitstream
 * passthrough so Vundabar's planner grants accurate **Direct Play** on TVs
 * while routing unsupported TrueHD/DTS on phones to **Direct Stream** (video
 * copy + multi-channel audio transcode).
 */
data class DeviceCapabilities(
    val videoCodecs: List<String>,
    val audioCodecs: List<String>,
    val audioPassthroughCodecs: List<String> = emptyList(),
    val containers: List<String>,
    val hdrFormats: List<String>,
    val dvProfiles: List<Int> = emptyList(),
    val maxAudioChannels: Int = 2,
    val deviceClass: String = "android_mobile",
    val supportsMultiAudioDirect: Boolean = true,
)

object DeviceMediaCapabilities {
    val NATIVE_ANDROID_CONTAINERS: List<String> = listOf("mkv", "mp4", "webm", "mov", "ts")

    fun probe(context: Context?): DeviceCapabilities {
        val video = linkedSetOf("h264")
        val audio = linkedSetOf("aac", "mp3", "opus", "vorbis", "flac", "pcm")
        val passthrough = linkedSetOf<String>()
        val hdr = linkedSetOf<String>()
        val dvProfiles = linkedSetOf<Int>()
        var maxChannels = 2

        runCatching {
            val list = MediaCodecList(MediaCodecList.ALL_CODECS)
            for (info in list.codecInfos) {
                if (info.isEncoder) continue
                for (type in info.supportedTypes) {
                    val mime = type.lowercase()
                    val caps = runCatching { info.getCapabilitiesForType(type) }.getOrNull()
                    val profiles = caps?.profileLevels?.map { it.profile }.orEmpty()
                    when (mime) {
                        "video/avc" -> {
                            video.add("h264")
                            if (profiles.contains(MediaCodecInfo.CodecProfileLevel.AVCProfileHigh10)) {
                                video.add("h264_high10")
                            }
                        }
                        "video/hevc" -> {
                            video.add("hevc")
                            if (profiles.any {
                                    it == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10 ||
                                        it == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10 ||
                                        it == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10Plus
                                }
                            ) {
                                video.add("hevc_main10")
                            }
                        }
                        "video/dolby-vision" -> {
                            for (p in profiles) {
                                when (p) {
                                    MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheSt -> dvProfiles.add(5)
                                    MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheDtr,
                                    MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheDtb,
                                    -> dvProfiles.add(7)
                                    MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheStn -> dvProfiles.add(8)
                                }
                            }
                        }
                        "video/x-vnd.on2.vp9" -> video.add("vp9")
                        "video/av01" -> video.add("av1")
                        "audio/ac3" -> audio.add("ac3")
                        "audio/eac3", "audio/eac3-joc" -> audio.add("eac3")
                        "audio/vnd.dts", "audio/vnd.dts.hd" -> audio.add("dts")
                        "audio/true-hd" -> audio.add("truehd")
                    }
                }
            }
        }

        val isTv = context?.packageManager?.hasSystemFeature(PackageManager.FEATURE_LEANBACK) == true

        if (context != null) {
            runCatching {
                val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                val devices = am?.getDevices(AudioManager.GET_DEVICES_OUTPUTS).orEmpty()
                for (dev in devices) {
                    val isExternalBitStream = dev.type == AudioDeviceInfo.TYPE_HDMI ||
                        dev.type == AudioDeviceInfo.TYPE_HDMI_ARC ||
                        (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                            dev.type == AudioDeviceInfo.TYPE_HDMI_EARC)
                    if (!isExternalBitStream) continue
                    val devMaxCh = dev.channelCounts.maxOrNull() ?: 2
                    if (devMaxCh > maxChannels) maxChannels = devMaxCh.coerceAtMost(8)
                    for (enc in dev.encodings) {
                        when (enc) {
                            AudioFormat.ENCODING_AC3 -> passthrough.add("ac3")
                            AudioFormat.ENCODING_E_AC3 -> passthrough.add("eac3")
                            AudioFormat.ENCODING_E_AC3_JOC -> {
                                passthrough.add("eac3")
                                passthrough.add("eac3_joc")
                            }
                            AudioFormat.ENCODING_DTS -> passthrough.add("dts")
                            AudioFormat.ENCODING_DTS_HD -> {
                                passthrough.add("dts")
                                passthrough.add("dts_hd_ma")
                            }
                            AudioFormat.ENCODING_DOLBY_TRUEHD -> {
                                passthrough.add("truehd")
                                passthrough.add("truehd_atmos")
                            }
                            else -> {
                                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
                                    (enc == AudioFormat.ENCODING_DTS_UHD_P1 || enc == AudioFormat.ENCODING_DTS_UHD_P2)
                                ) {
                                    passthrough.add("dts")
                                    passthrough.add("dts_x")
                                }
                            }
                        }
                    }
                }
            }
            runCatching {
                val display: Display? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    context.display
                } else {
                    @Suppress("DEPRECATION")
                    (context.getSystemService(Context.WINDOW_SERVICE) as? WindowManager)?.defaultDisplay
                }
                val supportedHdr = display?.hdrCapabilities?.supportedHdrTypes ?: IntArray(0)
                for (t in supportedHdr) {
                    when (t) {
                        Display.HdrCapabilities.HDR_TYPE_HDR10 -> hdr.add("hdr10")
                        Display.HdrCapabilities.HDR_TYPE_HDR10_PLUS -> hdr.add("hdr10_plus")
                        Display.HdrCapabilities.HDR_TYPE_HLG -> hdr.add("hlg")
                        Display.HdrCapabilities.HDR_TYPE_DOLBY_VISION -> hdr.add("dv")
                    }
                }
            }
        }

        return DeviceCapabilities(
            videoCodecs = video.toList(),
            audioCodecs = audio.toList(),
            audioPassthroughCodecs = passthrough.toList(),
            containers = NATIVE_ANDROID_CONTAINERS,
            hdrFormats = hdr.toList(),
            dvProfiles = dvProfiles.toList(),
            maxAudioChannels = maxChannels,
            deviceClass = if (isTv) "android_tv" else "android_mobile",
            supportsMultiAudioDirect = true,
        )
    }
}
