/*
 * Thin C wrapper around AOSP embdrv/sbc/encoder (Apache-2.0) so Rust FFI
 * does not depend on the exact C struct layout of SBC_ENC_PARAMS.
 */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "sbc_encoder.h"

typedef struct {
    SBC_ENC_PARAMS params;
} OpenA2dpSbcCtx;

void* opena2dp_sbc_create(int sample_rate_hz, int channel_mode, int bitrate_kbps) {
    OpenA2dpSbcCtx* ctx = (OpenA2dpSbcCtx*)calloc(1, sizeof(OpenA2dpSbcCtx));
    if (!ctx) {
        return NULL;
    }

    switch (sample_rate_hz) {
        case 16000: ctx->params.s16SamplingFreq = SBC_sf16000; break;
        case 32000: ctx->params.s16SamplingFreq = SBC_sf32000; break;
        case 44100: ctx->params.s16SamplingFreq = SBC_sf44100; break;
        default:    ctx->params.s16SamplingFreq = SBC_sf48000; break;
    }

    switch (channel_mode) {
        case 0:
            ctx->params.s16ChannelMode = SBC_MONO;
            ctx->params.s16NumOfChannels = 1;
            break;
        case 1:
            ctx->params.s16ChannelMode = SBC_DUAL;
            ctx->params.s16NumOfChannels = 2;
            break;
        case 2:
            ctx->params.s16ChannelMode = SBC_STEREO;
            ctx->params.s16NumOfChannels = 2;
            break;
        default:
            ctx->params.s16ChannelMode = SBC_JOINT_STEREO;
            ctx->params.s16NumOfChannels = 2;
            break;
    }

    ctx->params.s16NumOfSubBands = 8;
    ctx->params.s16NumOfBlocks = 16;
    ctx->params.s16AllocationMethod = SBC_LOUDNESS;

    /* SBC_Encoder_Init derives s16BitPool from u16BitRate.
     * Standard Joint Stereo/Stereo caps at 345 kbps (bitpool 53 @ 48 kHz).
     * SBC XQ (SBC_DUAL) supports 452-551 kbps (bitpool 38-47 @ 48 kHz, still <= 53 A2DP max!). */
    int max_kbps = (ctx->params.s16ChannelMode == SBC_DUAL) ? 551 : 345;
    if (bitrate_kbps < 128) bitrate_kbps = (ctx->params.s16ChannelMode == SBC_DUAL) ? 452 : 328;
    if (bitrate_kbps > max_kbps) bitrate_kbps = max_kbps;
    ctx->params.u16BitRate = (uint16_t)bitrate_kbps;
    ctx->params.s16BitPool = 53;

    SBC_Encoder_Init(&ctx->params);

    /* Ensure valid A2DP SBC bitpool range [2, 53] after init */
    if (ctx->params.s16BitPool < 2) ctx->params.s16BitPool = 2;
    if (ctx->params.s16BitPool > 53) ctx->params.s16BitPool = 53;

    return (void*)ctx;
}

int opena2dp_sbc_encode_frame(void* handle, int16_t* pcm_128_frames, uint8_t* out_buf) {
    if (!handle || !pcm_128_frames || !out_buf) {
        return -1;
    }
    OpenA2dpSbcCtx* ctx = (OpenA2dpSbcCtx*)handle;
    uint32_t written = SBC_Encode(&ctx->params, pcm_128_frames, out_buf);
    return (int)written;
}

void opena2dp_sbc_destroy(void* handle) {
    if (handle) {
        free(handle);
    }
}
