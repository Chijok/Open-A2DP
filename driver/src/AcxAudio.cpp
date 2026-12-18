// OpenA2DP ACX 1.1 Native Windows Audio Render Endpoint + Kernel PCM Ring Buffer
#include "driver_internal.h"

#define OPENA2DP_MAX_RT_PACKETS 2
#define OPENA2DP_SAMPLE_RATE    48000
#define OPENA2DP_CHANNELS       2
#define OPENA2DP_BITS           16
#define OPENA2DP_BLOCK_ALIGN    (OPENA2DP_CHANNELS * (OPENA2DP_BITS / 8))
#define OPENA2DP_BYTES_PER_SEC  (OPENA2DP_SAMPLE_RATE * OPENA2DP_BLOCK_ALIGN)

typedef struct _STREAM_CONTEXT {
    WDFDEVICE       Device;
    ACXSTREAM       Stream;
    WDFTIMER        Timer;
    ULONG           PacketCount;
    ULONG           PacketSize;
    ULONG           AllocSize;
    PVOID           PacketVa[OPENA2DP_MAX_RT_PACKETS];
    PMDL            PacketMdl[OPENA2DP_MAX_RT_PACKETS];
    PACX_RTPACKET   PacketsArray;
    volatile LONG   CurrentPacket;
    volatile LONG64 TotalFrames;
    volatile LONG   Running;
} STREAM_CONTEXT, *PSTREAM_CONTEXT;

WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(STREAM_CONTEXT, GetStreamContext)

static EVT_ACX_CIRCUIT_CREATE_STREAM             OpenA2dpEvtCircuitCreateStream;
static EVT_ACX_STREAM_PREPARE_HARDWARE           OpenA2dpEvtStreamPrepareHardware;
static EVT_ACX_STREAM_RELEASE_HARDWARE           OpenA2dpEvtStreamReleaseHardware;
static EVT_ACX_STREAM_RUN                        OpenA2dpEvtStreamRun;
static EVT_ACX_STREAM_PAUSE                      OpenA2dpEvtStreamPause;
static EVT_ACX_STREAM_GET_HW_LATENCY             OpenA2dpEvtStreamGetHwLatency;
static EVT_ACX_STREAM_ALLOCATE_RTPACKETS         OpenA2dpEvtStreamAllocateRtPackets;
static EVT_ACX_STREAM_FREE_RTPACKETS             OpenA2dpEvtStreamFreeRtPackets;
static EVT_ACX_STREAM_SET_RENDER_PACKET          OpenA2dpEvtStreamSetRenderPacket;
static EVT_ACX_STREAM_GET_CURRENT_PACKET         OpenA2dpEvtStreamGetCurrentPacket;
static EVT_ACX_STREAM_GET_PRESENTATION_POSITION  OpenA2dpEvtStreamGetPresentationPosition;
static EVT_WDF_TIMER                             OpenA2dpEvtStreamTimer;

// -----------------------------------------------------------------------------
// Kernel PCM Ring Buffer (Lock-Protected, 48 kHz 16-bit Stereo)
// -----------------------------------------------------------------------------
VOID OpenA2dpPushPcm(
    _In_ PDEVICE_CONTEXT Ctx,
    _In_reads_bytes_(Length) const UCHAR* Data,
    _In_ ULONG Length
) {
    if (!Data || Length == 0) {
        return;
    }

    WdfSpinLockAcquire(Ctx->PcmLock);
    for (ULONG i = 0; i < Length; ++i) {
        if (Ctx->PcmAvailable == OPENA2DP_PCM_RING_BYTES) {
            // Overwrite oldest byte if consumer lags behind
            Ctx->PcmReadPos = (Ctx->PcmReadPos + 1) % OPENA2DP_PCM_RING_BYTES;
            Ctx->PcmAvailable--;
        }
        Ctx->PcmRing[Ctx->PcmWritePos] = Data[i];
        Ctx->PcmWritePos = (Ctx->PcmWritePos + 1) % OPENA2DP_PCM_RING_BYTES;
        Ctx->PcmAvailable++;
    }
    WdfSpinLockRelease(Ctx->PcmLock);

    KeSetEvent(&Ctx->PcmDataEvent, IO_NO_INCREMENT, FALSE);
}

NTSTATUS OpenA2dpReadPcm(
    _In_ WDFDEVICE Device,
    _In_ POPENA2DP_PCM_READ_REQ Request,
    _Out_ POPENA2DP_PCM_READ_RESP Response
) {
    auto* ctx = GetDeviceContext(Device);

    // Save inputs before touching Response (METHOD_BUFFERED aliases both)
    ULONG maxBytes = Request->MaxBytes;
    ULONG timeoutMs = Request->TimeoutMs > 0 ? Request->TimeoutMs : 50;
    if (maxBytes == 0 || maxBytes > OPENA2DP_MAX_PCM_CHUNK) {
        maxBytes = OPENA2DP_MAX_PCM_CHUNK;
    }
    // Keep aligned to 4-byte stereo 16-bit frames
    maxBytes &= ~3UL;

    WdfSpinLockAcquire(ctx->PcmLock);
    ULONG avail = ctx->PcmAvailable;
    WdfSpinLockRelease(ctx->PcmLock);

    if (avail < maxBytes) {
        LARGE_INTEGER timeout;
        timeout.QuadPart = -10000LL * static_cast<LONGLONG>(timeoutMs);
        KeWaitForSingleObject(&ctx->PcmDataEvent, Executive, KernelMode, FALSE, &timeout);
    }

    RtlZeroMemory(Response, sizeof(*Response));
    Response->StreamRunning = static_cast<ULONG>(InterlockedCompareExchange(&ctx->AudioStreamRunning, 0, 0));

    WdfSpinLockAcquire(ctx->PcmLock);
    ULONG toCopy = min(ctx->PcmAvailable, maxBytes) & ~3UL;
    for (ULONG i = 0; i < toCopy; ++i) {
        Response->Data[i] = ctx->PcmRing[ctx->PcmReadPos];
        ctx->PcmReadPos = (ctx->PcmReadPos + 1) % OPENA2DP_PCM_RING_BYTES;
    }
    ctx->PcmAvailable -= toCopy;
    WdfSpinLockRelease(ctx->PcmLock);

    Response->BytesRead = toCopy;
    return STATUS_SUCCESS;
}

// -----------------------------------------------------------------------------
// ACX 1.1 Render Circuit Creation (Native Windows Sound Output Device)
// -----------------------------------------------------------------------------
NTSTATUS OpenA2dpCreateRenderCircuit(_In_ WDFDEVICE Device) {
    auto* devCtx = GetDeviceContext(Device);

    PACXCIRCUIT_INIT circuitInit = AcxCircuitInitAllocate(Device);
    if (!circuitInit) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    DECLARE_CONST_UNICODE_STRING(circuitName, L"OpenA2DP");
    NTSTATUS status = AcxCircuitInitAssignName(circuitInit, &circuitName);
    if (!NT_SUCCESS(status)) {
        AcxCircuitInitFree(circuitInit);
        return status;
    }

    AcxCircuitInitSetCircuitType(circuitInit, AcxCircuitTypeRender);

    status = AcxCircuitInitAssignAcxCreateStreamCallback(circuitInit, OpenA2dpEvtCircuitCreateStream);
    if (!NT_SUCCESS(status)) {
        AcxCircuitInitFree(circuitInit);
        return status;
    }

    WDF_OBJECT_ATTRIBUTES attrs;
    WDF_OBJECT_ATTRIBUTES_INIT(&attrs);
    ACXCIRCUIT circuit = nullptr;
    status = AcxCircuitCreate(Device, &attrs, &circuitInit, &circuit);
    if (!NT_SUCCESS(status)) {
        if (circuitInit) {
            AcxCircuitInitFree(circuitInit);
        }
        return status;
    }

    // Pin 0: Host Render Streaming Pin (OS -> Driver)
    ACX_PIN_CONFIG hostPinCfg;
    ACX_PIN_CONFIG_INIT(&hostPinCfg);
    hostPinCfg.Type = AcxPinTypeSink;
    hostPinCfg.Communication = AcxPinCommunicationSink;
    hostPinCfg.Category = &KSCATEGORY_AUDIO;
    

    ACXPIN pins[2] = {};
    WDF_OBJECT_ATTRIBUTES pinAttrs;
    WDF_OBJECT_ATTRIBUTES_INIT(&pinAttrs);
    status = AcxPinCreate(circuit, &pinAttrs, &hostPinCfg, &pins[0]);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    // Advertise native 48 kHz 16-bit Stereo PCM format on Host Pin
    KSDATAFORMAT_WAVEFORMATEXTENSIBLE fmt48 = {};
    fmt48.DataFormat.FormatSize = sizeof(fmt48);
    fmt48.DataFormat.MajorFormat = KSDATAFORMAT_TYPE_AUDIO;
    fmt48.DataFormat.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;
    fmt48.DataFormat.Specifier = KSDATAFORMAT_SPECIFIER_WAVEFORMATEX;
    fmt48.WaveFormatExt.Format.wFormatTag = WAVE_FORMAT_EXTENSIBLE;
    fmt48.WaveFormatExt.Format.nChannels = OPENA2DP_CHANNELS;
    fmt48.WaveFormatExt.Format.nSamplesPerSec = OPENA2DP_SAMPLE_RATE;
    fmt48.WaveFormatExt.Format.nAvgBytesPerSec = OPENA2DP_BYTES_PER_SEC;
    fmt48.WaveFormatExt.Format.nBlockAlign = OPENA2DP_BLOCK_ALIGN;
    fmt48.WaveFormatExt.Format.wBitsPerSample = OPENA2DP_BITS;
    fmt48.WaveFormatExt.Format.cbSize = sizeof(WAVEFORMATEXTENSIBLE) - sizeof(WAVEFORMATEX);
    fmt48.WaveFormatExt.Samples.wValidBitsPerSample = OPENA2DP_BITS;
    fmt48.WaveFormatExt.dwChannelMask = KSAUDIO_SPEAKER_STEREO;
    fmt48.WaveFormatExt.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;

    ACX_DATAFORMAT_CONFIG fmtCfg;
    ACX_DATAFORMAT_CONFIG_INIT_KS(&fmtCfg, &fmt48);
    WDF_OBJECT_ATTRIBUTES fmtAttrs;
    WDF_OBJECT_ATTRIBUTES_INIT(&fmtAttrs);
    fmtAttrs.ParentObject = circuit;

    ACXDATAFORMAT acxFmt = nullptr;
    status = AcxDataFormatCreate(Device, &fmtAttrs, &fmtCfg, &acxFmt);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    ACXDATAFORMATLIST fmtList = AcxPinGetRawDataFormatList(pins[0]);
    if (!fmtList) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    status = AcxDataFormatListAssignDefaultDataFormat(fmtList, acxFmt);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    // Pin 1: Bridge Pin (Headphones output jack)
    ACX_PIN_CONFIG bridgePinCfg;
    ACX_PIN_CONFIG_INIT(&bridgePinCfg);
    bridgePinCfg.Type = AcxPinTypeSource;
    bridgePinCfg.Communication = AcxPinCommunicationNone;
    bridgePinCfg.Category = &KSNODETYPE_HEADPHONES;

    WDF_OBJECT_ATTRIBUTES_INIT(&pinAttrs);
    status = AcxPinCreate(circuit, &pinAttrs, &bridgePinCfg, &pins[1]);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    ACX_JACK_CONFIG jackCfg;
    ACX_JACK_CONFIG_INIT(&jackCfg);
    jackCfg.Description.ChannelMapping = KSAUDIO_SPEAKER_STEREO;
    jackCfg.Description.Color = 0x00000000;

    WDF_OBJECT_ATTRIBUTES jackAttrs;
    WDF_OBJECT_ATTRIBUTES_INIT(&jackAttrs);
    jackAttrs.ParentObject = pins[1];
    ACXJACK jack = nullptr;
    status = AcxJackCreate(pins[1], &jackAttrs, &jackCfg, &jack);
    if (!NT_SUCCESS(status)) {
        return status;
    }
    status = AcxPinAddJacks(pins[1], &jack, 1);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    status = AcxCircuitAddPins(circuit, pins, ARRAYSIZE(pins));
    if (!NT_SUCCESS(status)) {
        return status;
    }

    status = AcxDeviceAddCircuit(Device, circuit);
    if (NT_SUCCESS(status)) {
        devCtx->RenderCircuit = circuit;
    }
    return status;
}

// -----------------------------------------------------------------------------
// ACX Real-Time Render Stream Callbacks
// -----------------------------------------------------------------------------
static NTSTATUS OpenA2dpEvtCircuitCreateStream(
    _In_ WDFDEVICE Device,
    _In_ ACXCIRCUIT Circuit,
    _In_ ACXPIN Pin,
    _In_ PACXSTREAM_INIT StreamInit,
    _In_ ACXDATAFORMAT StreamFormat,
    _In_ const GUID* SignalProcessingMode,
    _In_ ACXOBJECTBAG VarArguments
) {
    UNREFERENCED_PARAMETER(Pin);
    UNREFERENCED_PARAMETER(StreamFormat);
    UNREFERENCED_PARAMETER(SignalProcessingMode);
    UNREFERENCED_PARAMETER(VarArguments);

    ACX_STREAM_CALLBACKS streamCbs;
    ACX_STREAM_CALLBACKS_INIT(&streamCbs);
    streamCbs.EvtAcxStreamPrepareHardware = OpenA2dpEvtStreamPrepareHardware;
    streamCbs.EvtAcxStreamReleaseHardware = OpenA2dpEvtStreamReleaseHardware;
    streamCbs.EvtAcxStreamRun = OpenA2dpEvtStreamRun;
    streamCbs.EvtAcxStreamPause = OpenA2dpEvtStreamPause;

    NTSTATUS status = AcxStreamInitAssignAcxStreamCallbacks(StreamInit, &streamCbs);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    ACX_RT_STREAM_CALLBACKS rtCbs;
    ACX_RT_STREAM_CALLBACKS_INIT(&rtCbs);
    rtCbs.EvtAcxStreamGetHwLatency = OpenA2dpEvtStreamGetHwLatency;
    rtCbs.EvtAcxStreamAllocateRtPackets = OpenA2dpEvtStreamAllocateRtPackets;
    rtCbs.EvtAcxStreamFreeRtPackets = OpenA2dpEvtStreamFreeRtPackets;
    rtCbs.EvtAcxStreamSetRenderPacket = OpenA2dpEvtStreamSetRenderPacket;
    rtCbs.EvtAcxStreamGetCurrentPacket = OpenA2dpEvtStreamGetCurrentPacket;
    rtCbs.EvtAcxStreamGetPresentationPosition = OpenA2dpEvtStreamGetPresentationPosition;

    status = AcxStreamInitAssignAcxRtStreamCallbacks(StreamInit, &rtCbs);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    WDF_OBJECT_ATTRIBUTES attrs;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attrs, STREAM_CONTEXT);

    ACXSTREAM stream = nullptr;
    status = AcxRtStreamCreate(Device, Circuit, &attrs, &StreamInit, &stream);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    auto* sCtx = GetStreamContext(stream);
    RtlZeroMemory(sCtx, sizeof(*sCtx));
    sCtx->Device = Device;
    sCtx->Stream = stream;

    WDF_TIMER_CONFIG timerCfg;
    WDF_TIMER_CONFIG_INIT_PERIODIC(&timerCfg, OpenA2dpEvtStreamTimer, 10);
    timerCfg.TolerableDelay = 0;

    WDF_OBJECT_ATTRIBUTES timerAttrs;
    WDF_OBJECT_ATTRIBUTES_INIT(&timerAttrs);
    timerAttrs.ParentObject = stream;

    return WdfTimerCreate(&timerCfg, &timerAttrs, &sCtx->Timer);
}

static NTSTATUS OpenA2dpEvtStreamAllocateRtPackets(
    _In_ ACXSTREAM Stream,
    _In_ ULONG PacketCount,
    _In_ ULONG PacketSize,
    _Out_ PACX_RTPACKET* Packets
) {
    auto* sCtx = GetStreamContext(Stream);
    if (PacketCount == 0 || PacketCount > OPENA2DP_MAX_RT_PACKETS || PacketSize == 0) {
        return STATUS_INVALID_PARAMETER;
    }

    ULONG allocSize = static_cast<ULONG>(ROUND_TO_PAGES(PacketSize));
    auto* packets = static_cast<PACX_RTPACKET>(
        ExAllocatePool2(POOL_FLAG_NON_PAGED, sizeof(ACX_RTPACKET) * PacketCount, OPENA2DP_POOL_TAG)
    );
    if (!packets) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    for (ULONG i = 0; i < PacketCount; ++i) {
        PVOID va = ExAllocatePool2(POOL_FLAG_NON_PAGED, allocSize, OPENA2DP_POOL_TAG);
        if (!va) {
            // Cleanup on partial failure
            for (ULONG j = 0; j < i; ++j) {
                IoFreeMdl(sCtx->PacketMdl[j]);
                ExFreePoolWithTag(sCtx->PacketVa[j], OPENA2DP_POOL_TAG);
                sCtx->PacketMdl[j] = nullptr;
                sCtx->PacketVa[j] = nullptr;
            }
            ExFreePoolWithTag(packets, OPENA2DP_POOL_TAG);
            return STATUS_INSUFFICIENT_RESOURCES;
        }
        RtlZeroMemory(va, allocSize);

        PMDL mdl = IoAllocateMdl(va, allocSize, FALSE, FALSE, nullptr);
        if (!mdl) {
            ExFreePoolWithTag(va, OPENA2DP_POOL_TAG);
            for (ULONG j = 0; j < i; ++j) {
                IoFreeMdl(sCtx->PacketMdl[j]);
                ExFreePoolWithTag(sCtx->PacketVa[j], OPENA2DP_POOL_TAG);
                sCtx->PacketMdl[j] = nullptr;
                sCtx->PacketVa[j] = nullptr;
            }
            ExFreePoolWithTag(packets, OPENA2DP_POOL_TAG);
            return STATUS_INSUFFICIENT_RESOURCES;
        }
        MmBuildMdlForNonPagedPool(mdl);

        sCtx->PacketVa[i] = va;
        sCtx->PacketMdl[i] = mdl;

        ACX_RTPACKET_INIT(&packets[i]);
        WDF_MEMORY_DESCRIPTOR_INIT_MDL(&packets[i].RtPacketBuffer, mdl, allocSize);
        packets[i].RtPacketOffset = 0;
        packets[i].RtPacketSize = PacketSize;
    }

    sCtx->PacketCount = PacketCount;
    sCtx->PacketSize = PacketSize;
    sCtx->AllocSize = allocSize;
    sCtx->PacketsArray = packets;
    *Packets = packets;
    return STATUS_SUCCESS;
}

static VOID OpenA2dpEvtStreamFreeRtPackets(
    _In_ ACXSTREAM Stream,
    _In_ PACX_RTPACKET Packets,
    _In_ ULONG PacketCount
) {
    UNREFERENCED_PARAMETER(PacketCount);
    auto* sCtx = GetStreamContext(Stream);

    if (sCtx->Timer) {
        WdfTimerStop(sCtx->Timer, TRUE);
    }

    for (ULONG i = 0; i < OPENA2DP_MAX_RT_PACKETS; ++i) {
        if (sCtx->PacketMdl[i]) {
            IoFreeMdl(sCtx->PacketMdl[i]);
            sCtx->PacketMdl[i] = nullptr;
        }
        if (sCtx->PacketVa[i]) {
            ExFreePoolWithTag(sCtx->PacketVa[i], OPENA2DP_POOL_TAG);
            sCtx->PacketVa[i] = nullptr;
        }
    }
    if (Packets) {
        ExFreePoolWithTag(Packets, OPENA2DP_POOL_TAG);
    }
    sCtx->PacketsArray = nullptr;
    sCtx->PacketCount = 0;
    sCtx->PacketSize = 0;
}

static NTSTATUS OpenA2dpEvtStreamPrepareHardware(_In_ ACXSTREAM Stream) {
    auto* sCtx = GetStreamContext(Stream);
    InterlockedExchange(&sCtx->CurrentPacket, 0);
    InterlockedExchange64(&sCtx->TotalFrames, 0);
    return STATUS_SUCCESS;
}

static NTSTATUS OpenA2dpEvtStreamReleaseHardware(_In_ ACXSTREAM Stream) {
    auto* sCtx = GetStreamContext(Stream);
    auto* devCtx = GetDeviceContext(sCtx->Device);
    InterlockedExchange(&sCtx->Running, 0);
    InterlockedExchange(&devCtx->AudioStreamRunning, 0);
    if (sCtx->Timer) {
        WdfTimerStop(sCtx->Timer, TRUE);
    }
    return STATUS_SUCCESS;
}

static NTSTATUS OpenA2dpEvtStreamRun(_In_ ACXSTREAM Stream) {
    auto* sCtx = GetStreamContext(Stream);
    auto* devCtx = GetDeviceContext(sCtx->Device);

    ULONG periodMs = 10;
    if (sCtx->PacketSize > 0) {
        periodMs = max(1UL, (sCtx->PacketSize * 1000UL) / OPENA2DP_BYTES_PER_SEC);
    }

    InterlockedExchange(&sCtx->Running, 1);
    InterlockedExchange(&devCtx->AudioStreamRunning, 1);

    // Re-create timer if period differs from 10ms, otherwise start directly
    WdfTimerStart(sCtx->Timer, WDF_REL_TIMEOUT_IN_MS(periodMs));
    return STATUS_SUCCESS;
}

static NTSTATUS OpenA2dpEvtStreamPause(_In_ ACXSTREAM Stream) {
    auto* sCtx = GetStreamContext(Stream);
    auto* devCtx = GetDeviceContext(sCtx->Device);
    InterlockedExchange(&sCtx->Running, 0);
    InterlockedExchange(&devCtx->AudioStreamRunning, 0);
    if (sCtx->Timer) {
        WdfTimerStop(sCtx->Timer, FALSE);
    }
    return STATUS_SUCCESS;
}

static NTSTATUS OpenA2dpEvtStreamGetHwLatency(
    _In_ ACXSTREAM Stream,
    _Out_ ULONG* FifoSize,
    _Out_ ULONG* Delay
) {
    auto* sCtx = GetStreamContext(Stream);
    *FifoSize = sCtx->PacketSize > 0 ? sCtx->PacketSize : 1920;
    *Delay = 1920; // ~10 ms
    return STATUS_SUCCESS;
}

static NTSTATUS OpenA2dpEvtStreamSetRenderPacket(
    _In_ ACXSTREAM Stream,
    _In_ ULONG Packet,
    _In_ ULONG Flags,
    _In_ ULONG EosPacketLength
) {
    UNREFERENCED_PARAMETER(Stream);
    UNREFERENCED_PARAMETER(Packet);
    UNREFERENCED_PARAMETER(Flags);
    UNREFERENCED_PARAMETER(EosPacketLength);
    return STATUS_SUCCESS;
}

static NTSTATUS OpenA2dpEvtStreamGetCurrentPacket(
    _In_ ACXSTREAM Stream,
    _Out_ PULONG CurrentPacket
) {
    auto* sCtx = GetStreamContext(Stream);
    *CurrentPacket = static_cast<ULONG>(InterlockedCompareExchange(&sCtx->CurrentPacket, 0, 0));
    return STATUS_SUCCESS;
}

static NTSTATUS OpenA2dpEvtStreamGetPresentationPosition(
    _In_ ACXSTREAM Stream,
    _Out_ PULONGLONG PositionInBlocks,
    _Out_ PULONGLONG QPCPosition
) {
    auto* sCtx = GetStreamContext(Stream);
    LARGE_INTEGER qpc = KeQueryPerformanceCounter(nullptr);
    *PositionInBlocks = static_cast<ULONGLONG>(InterlockedCompareExchange64(&sCtx->TotalFrames, 0, 0));
    *QPCPosition = static_cast<ULONGLONG>(qpc.QuadPart);
    return STATUS_SUCCESS;
}

static VOID OpenA2dpEvtStreamTimer(_In_ WDFTIMER Timer) {
    ACXSTREAM stream = static_cast<ACXSTREAM>(WdfTimerGetParentObject(Timer));
    auto* sCtx = GetStreamContext(stream);
    if (InterlockedCompareExchange(&sCtx->Running, 0, 0) == 0 || sCtx->PacketCount == 0 || sCtx->PacketSize == 0) {
        return;
    }

    auto* devCtx = GetDeviceContext(sCtx->Device);
    ULONG completed = static_cast<ULONG>(InterlockedIncrement(&sCtx->CurrentPacket) - 1);
    ULONG bufIdx = completed % sCtx->PacketCount;

    if (sCtx->PacketVa[bufIdx]) {
        OpenA2dpPushPcm(devCtx, static_cast<const UCHAR*>(sCtx->PacketVa[bufIdx]), sCtx->PacketSize);
    }

    InterlockedExchangeAdd64(&sCtx->TotalFrames, static_cast<LONG64>(sCtx->PacketSize / OPENA2DP_BLOCK_ALIGN));

    LARGE_INTEGER qpc = KeQueryPerformanceCounter(nullptr);
    (void)AcxRtStreamNotifyPacketComplete(stream, completed, static_cast<ULONGLONG>(qpc.QuadPart));
}

