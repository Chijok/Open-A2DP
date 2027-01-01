#pragma once

#include <ntddk.h>

#define FILE_DEVICE_OPENA2DP      0x8A2D
#define OPENA2DP_MAX_PCM_CHUNK    3840

#define IOCTL_OPENA2DP_READ_PCM \
    CTL_CODE(FILE_DEVICE_OPENA2DP, 0x805, METHOD_BUFFERED, FILE_READ_ACCESS)

#pragma pack(push, 1)
typedef struct _OPENA2DP_PCM_READ_REQ {
    ULONG MaxBytes;
    ULONG TimeoutMs;
} OPENA2DP_PCM_READ_REQ, *POPENA2DP_PCM_READ_REQ;

typedef struct _OPENA2DP_PCM_READ_RESP {
    ULONG BytesRead;
    // Bit 0: StreamRunning (1 = running, 0 = stopped)
    // Bits 8..31: Active WaveRT capture sample rate in Hz (44100 / 48000 / 88200 / 96000)
    ULONG StreamRunning;
    UCHAR Data[OPENA2DP_MAX_PCM_CHUNK];
} OPENA2DP_PCM_READ_RESP, *POPENA2DP_PCM_READ_RESP;
#pragma pack(pop)
