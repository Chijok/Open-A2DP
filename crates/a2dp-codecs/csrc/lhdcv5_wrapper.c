// OpenA2DP C99 wrapper for portable AOSP LHDC v5 encoder (Apache-2.0)
#include "lhdcv5_enc.h"
#include <stdint.h>
#include <stddef.h>

static uint32_t map_bitrate_to_quality(uint32_t bitrate_kbps) {
    if (bitrate_kbps <= 64)  return LHDC_QUALITY_LOW0;
    if (bitrate_kbps <= 160) return LHDC_QUALITY_LOW1;
    if (bitrate_kbps <= 192) return LHDC_QUALITY_LOW2;
    if (bitrate_kbps <= 256) return LHDC_QUALITY_LOW3;
    if (bitrate_kbps <= 320) return LHDC_QUALITY_LOW4;
    if (bitrate_kbps <= 400) return LHDC_QUALITY_LOW;
    if (bitrate_kbps <= 500) return LHDC_QUALITY_MID;
    if (bitrate_kbps <= 900) return LHDC_QUALITY_HIGH;
    return LHDC_QUALITY_HIGH1;
}

void* opena2dp_lhdcv5_create(
    uint32_t sample_rate_hz,
    uint32_t bitrate_kbps,
    uint32_t mtu,
    uint32_t* out_block_samples
) {
    if (!out_block_samples) {
        return NULL;
    }
    lhdcv5_enc_t* enc = lhdcv5_enc_new(LHDC_VERSION_1);
    if (!enc) {
        return NULL;
    }
    uint32_t rate = sample_rate_hz;
    if (rate != 44100 && rate != 48000 && rate != 96000) {
        rate = 48000;
    }
    uint32_t quality = map_bitrate_to_quality(bitrate_kbps);
    uint32_t link_mtu = (mtu >= 900) ? LHDC_MTU_3MBPS : LHDC_MTU_2MBPS;

    int32_t rc = lhdcv5_enc_init_encoder(
        enc,
        rate,
        16, /* s16le interleaved stereo */
        quality,
        link_mtu,
        LHDC_ENC_INTERVAL_20MS
    );
    if (rc != LHDC_FRET_SUCCESS) {
        lhdcv5_enc_free(enc);
        return NULL;
    }
    uint32_t block = 0;
    if (lhdcv5_enc_get_block_size(enc, &block) != LHDC_FRET_SUCCESS || block == 0) {
        lhdcv5_enc_free(enc);
        return NULL;
    }
    *out_block_samples = block;
    return (void*)enc;
}

int32_t opena2dp_lhdcv5_encode(
    void* handle,
    const int16_t* pcm_stereo,
    uint32_t block_samples,
    uint8_t* out_buf,
    uint32_t out_cap,
    uint32_t* out_written,
    uint32_t* out_frames
) {
    if (!handle || !pcm_stereo || !out_buf || !out_written || !out_frames) {
        return -1;
    }
    *out_written = 0;
    *out_frames = 0;
    size_t pcm_bytes = (size_t)block_samples * 4u; /* 2 channels * 2 bytes (s16le) */
    return lhdcv5_enc_encode(
        (lhdcv5_enc_t*)handle,
        (const uint8_t*)pcm_stereo,
        pcm_bytes,
        out_buf,
        (size_t)out_cap,
        out_written,
        out_frames
    );
}

void opena2dp_lhdcv5_destroy(void* handle) {
    if (handle) {
        lhdcv5_enc_free((lhdcv5_enc_t*)handle);
    }
}
