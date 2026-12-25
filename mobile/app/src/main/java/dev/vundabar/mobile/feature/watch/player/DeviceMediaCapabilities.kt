package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import android.media.AudioFormat
import android.media.AudioManager
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.os.Build
import android.view.Display

/**
 * Hardware/OS media capability snapshot probed once per playback session from
 * Android's `MediaCodecList`, `Display.HdrCapabilities`, and `AudioManager`.
 *
 * Sent inside `PlaybackInfoRequest` so Vundabar's planner grants Android
 * **Direct Play** for MKV/MP4/WebM with native multi-audio & HDR instead of
 * unnecessary server remuxing or transcoding.
 */
data class DeviceCapabilities(
    val videoCodecs: List<String>,
    val audioCodecs: List<String>,
    val containers: List<String>,
    val hdrFormats: List<String>,
    val supportsMultiAudioDirect: Boolean = true,
)

object DeviceMediaCapabilities {
    val NATIVE_ANDROID_CONTAINERS: List<String> = listOf("mkv", "mp4", "webm", "mov", "ts")

    fun probe(context: Context?): DeviceCapabilities {
        val video = linkedSetOf("h264")
        val audio = linkedSetOf("aac", "mp3", "opus", "vorbis", "flac", "pcm")
        val hdr = linkedSetOf<String>()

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

        if (context != null) {
            runCatching {
                val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                val devices = am?.getDevices(AudioManager.GET_DEVICES_OUTPUTS).orEmpty()
                for (dev in devices) {
                    for (enc in dev.encodings) {
                        when (enc) {
                            AudioFormat.ENCODING_AC3 -> audio.add("ac3")
                            AudioFormat.ENCODING_E_AC3 -> audio.add("eac3")
                            AudioFormat.ENCODING_DTS, AudioFormat.ENCODING_DTS_HD -> audio.add("dts")
                            AudioFormat.ENCODING_DOLBY_TRUEHD -> audio.add("truehd")
                        }
                    }
                }
            }
            runCatching {
                val display: Display? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    context.display
                } else {
                    null
                }
                val supportedHdr = display?.hdrCapabilities?.supportedHdrTypes ?: IntArray(0)
                for (t in supportedHdr) {
                    when (t) {
                        Display.HdrCapabilities.HDR_TYPE_HDR10 -> hdr.add("hdr10")
                        Display.HdrCapabilities.HDR_TYPE_HDR10_PLUS -> hdr.add("hdr10plus")
                        Display.HdrCapabilities.HDR_TYPE_HLG -> hdr.add("hlg")
                        Display.HdrCapabilities.HDR_TYPE_DOLBY_VISION -> hdr.add("dv")
                    }
                }
            }
        }

        return DeviceCapabilities(
            videoCodecs = video.toList(),
            audioCodecs = audio.toList(),
            containers = NATIVE_ANDROID_CONTAINERS,
            hdrFormats = hdr.toList(),
            supportsMultiAudioDirect = true,
        )
    }
}
