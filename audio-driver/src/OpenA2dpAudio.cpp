// OpenA2DP Audio v0.29 — Pure WDM PortCls WaveRT + Topology Virtual Audio Driver
// Exposes "OpenA2DP Audio" (44.1 / 48 / 88.2 / 96 kHz, 16-bit Stereo Headphones) in Windows Sound Settings
// and streams native captured PCM frames + active sample rate to user-mode via \\.\OpenA2dpAudio.
//
// License: Apache-2.0 (Clean-room original implementation)

#include <initguid.h>
#include <ntddk.h>
#include <windef.h>
#define NOBITMAP
#include <mmreg.h>
#include <ks.h>
#include <ksmedia.h>
#include <portcls.h>
#include "open_a2dp_audio_ioctl.h"

#define OPENA2DP_AUDIO_TAG        'AD2O'
#define OPENA2DP_DEFAULT_RATE     48000
#define OPENA2DP_MIN_SAMPLE_RATE  44100
#define OPENA2DP_MAX_SAMPLE_RATE  96000
#define OPENA2DP_CHANNELS         2
#define OPENA2DP_BITS_PER_SAMPLE  16
#define OPENA2DP_BLOCK_ALIGN      4
#define OPENA2DP_MAX_10MS_BYTES   ((OPENA2DP_MAX_SAMPLE_RATE * OPENA2DP_BLOCK_ALIGN) / 100) // 3840 bytes @ 96 kHz
#define OPENA2DP_PCM_RING_BYTES   (OPENA2DP_MAX_10MS_BYTES * 16)                             // 61440 bytes (>= 160 ms @ 96 kHz)
#define OPENA2DP_DPC_CHUNK_BYTES  (OPENA2DP_MAX_10MS_BYTES * 4)                              // 15360 bytes (40 ms @ 96 kHz)

#define CONTROL_DEVICE_NAME       L"\\Device\\OpenA2dpAudio"
#define CONTROL_SYMLINK_NAME      L"\\DosDevices\\OpenA2dpAudio"

static BOOLEAN IsSupportedSampleRate(ULONG Rate) {
    return (Rate == 44100 || Rate == 48000 || Rate == 88200 || Rate == 96000);
}

static ULONG Calc10MsBytes(ULONG Rate) {
    ULONG b = (Rate * OPENA2DP_BLOCK_ALIGN) / 100;
    return b & ~static_cast<ULONG>(OPENA2DP_BLOCK_ALIGN - 1);
}

// ============================================================================
// Kernel C++ placement / operator new & delete (no CRT required)
// ============================================================================
static PVOID AllocKernel(size_t Size) {
    PVOID ptr = ExAllocatePool2(POOL_FLAG_NON_PAGED, Size, OPENA2DP_AUDIO_TAG);
    if (ptr) {
        RtlZeroMemory(ptr, Size);
    }
    return ptr;
}

static VOID FreeKernel(PVOID Ptr) {
    if (Ptr) {
        ExFreePoolWithTag(Ptr, OPENA2DP_AUDIO_TAG);
    }
}

void* __cdecl operator new(size_t Size) {
    return AllocKernel(Size);
}

void __cdecl operator delete(void* Ptr) noexcept {
    FreeKernel(Ptr);
}

void __cdecl operator delete(void* Ptr, size_t) noexcept {
    FreeKernel(Ptr);
}

// ============================================================================
// Global PCM Ring Buffer & Control Device State
// ============================================================================
typedef struct _OPENA2DP_PCM_RING {
    KSPIN_LOCK    Lock;
    KEVENT        DataEvent;
    UCHAR         Buffer[OPENA2DP_PCM_RING_BYTES];
    ULONG         ReadPos;
    ULONG         WritePos;
    ULONG         Available;
    volatile LONG StreamRunning;
    volatile LONG SampleRateHz;
} OPENA2DP_PCM_RING;

static OPENA2DP_PCM_RING g_Ring;
static PDEVICE_OBJECT    g_ControlDevice = nullptr;
static PDRIVER_DISPATCH  g_OrigCreate = nullptr;
static PDRIVER_DISPATCH  g_OrigClose = nullptr;
static PDRIVER_DISPATCH  g_OrigDeviceControl = nullptr;
static PDRIVER_UNLOAD    g_OrigUnload = nullptr;

static VOID RingResetOnRateChange(ULONG NewRateHz) {
    KIRQL irql;
    KeAcquireSpinLock(&g_Ring.Lock, &irql);
    if (static_cast<ULONG>(g_Ring.SampleRateHz) != NewRateHz) {
        g_Ring.ReadPos = 0;
        g_Ring.WritePos = 0;
        g_Ring.Available = 0;
        g_Ring.SampleRateHz = static_cast<LONG>(NewRateHz);
    }
    KeReleaseSpinLock(&g_Ring.Lock, irql);
}

static VOID RingPushPcm(_In_reads_bytes_(Length) const UCHAR* Data, _In_ ULONG Length) {
    if (!Data || Length == 0) {
        return;
    }

    KIRQL irql;
    KeAcquireSpinLock(&g_Ring.Lock, &irql);

    ULONG offset = 0;
    if (Length > OPENA2DP_PCM_RING_BYTES) {
        offset = Length - OPENA2DP_PCM_RING_BYTES;
        Length = OPENA2DP_PCM_RING_BYTES;
    }

    ULONG space = OPENA2DP_PCM_RING_BYTES - g_Ring.Available;
    if (Length > space) {
        ULONG drop = Length - space;
        g_Ring.ReadPos = (g_Ring.ReadPos + drop) % OPENA2DP_PCM_RING_BYTES;
        g_Ring.Available -= drop;
    }

    ULONG first = OPENA2DP_PCM_RING_BYTES - g_Ring.WritePos;
    if (first > Length) {
        first = Length;
    }
    RtlCopyMemory(&g_Ring.Buffer[g_Ring.WritePos], Data + offset, first);
    if (Length > first) {
        RtlCopyMemory(&g_Ring.Buffer[0], Data + offset + first, Length - first);
    }

    g_Ring.WritePos = (g_Ring.WritePos + Length) % OPENA2DP_PCM_RING_BYTES;
    g_Ring.Available += Length;

    KeReleaseSpinLock(&g_Ring.Lock, irql);
    KeSetEvent(&g_Ring.DataEvent, IO_NO_INCREMENT, FALSE);
}

static NTSTATUS RingReadPcm(_In_ POPENA2DP_PCM_READ_REQ Req, _Out_ POPENA2DP_PCM_READ_RESP Resp) {
    // Copy METHOD_BUFFERED inputs BEFORE zeroing output buffer (they alias the same SystemBuffer!)
    ULONG maxBytes = Req->MaxBytes;
    ULONG timeoutMs = Req->TimeoutMs;

    if (maxBytes == 0 || maxBytes > OPENA2DP_MAX_PCM_CHUNK) {
        maxBytes = OPENA2DP_MAX_PCM_CHUNK;
    }
    if (timeoutMs == 0) {
        timeoutMs = 20;
    }
    if (timeoutMs > 1000) {
        timeoutMs = 1000;
    }

    RtlZeroMemory(Resp, sizeof(*Resp));

    KIRQL irql;
    KeAcquireSpinLock(&g_Ring.Lock, &irql);
    ULONG avail = g_Ring.Available;
    KeReleaseSpinLock(&g_Ring.Lock, irql);

    if (avail == 0) {
        LARGE_INTEGER timeout;
        timeout.QuadPart = -10000LL * static_cast<LONGLONG>(timeoutMs);
        KeWaitForSingleObject(&g_Ring.DataEvent, Executive, KernelMode, FALSE, &timeout);
    }

    KeAcquireSpinLock(&g_Ring.Lock, &irql);
    ULONG toCopy = g_Ring.Available;
    if (toCopy > maxBytes) {
        toCopy = maxBytes;
    }
    if (toCopy > 0) {
        ULONG first = OPENA2DP_PCM_RING_BYTES - g_Ring.ReadPos;
        if (first > toCopy) {
            first = toCopy;
        }
        RtlCopyMemory(Resp->Data, &g_Ring.Buffer[g_Ring.ReadPos], first);
        if (toCopy > first) {
            RtlCopyMemory(Resp->Data + first, &g_Ring.Buffer[0], toCopy - first);
        }
        g_Ring.ReadPos = (g_Ring.ReadPos + toCopy) % OPENA2DP_PCM_RING_BYTES;
        g_Ring.Available -= toCopy;
    }
    ULONG rateHz = static_cast<ULONG>(g_Ring.SampleRateHz);
    KeReleaseSpinLock(&g_Ring.Lock, irql);

    if (!IsSupportedSampleRate(rateHz)) {
        rateHz = OPENA2DP_DEFAULT_RATE;
    }
    Resp->BytesRead = toCopy;
    // Bit 0: running flag; Bits 8..31: active capture sample rate in Hz
    Resp->StreamRunning = (rateHz << 8) | ((g_Ring.StreamRunning != 0) ? 1UL : 0UL);
    return STATUS_SUCCESS;
}

// ============================================================================
// WaveRT Stream Implementation (IMiniportWaveRTStream)
// ============================================================================
class COpenA2dpWaveRTStream final : public IMiniportWaveRTStream {
public:
    COpenA2dpWaveRTStream(PPORTWAVERTSTREAM PortStream)
        : m_RefCount(1),
          m_PortStream(PortStream),
          m_State(KSSTATE_STOP),
          m_SampleRate(OPENA2DP_DEFAULT_RATE),
          m_BytesPerSec(OPENA2DP_DEFAULT_RATE * OPENA2DP_BLOCK_ALIGN),
          m_10MsBytes(Calc10MsBytes(OPENA2DP_DEFAULT_RATE)),
          m_BufferMdl(nullptr),
          m_BufferVa(nullptr),
          m_BufferSize(0),
          m_LastReadOffset(0),
          m_PlayPosition(0),
          m_BasePosition(0),
          m_TimerActive(FALSE) {
        if (m_PortStream) {
            m_PortStream->AddRef();
        }
        KeInitializeSpinLock(&m_PosLock);
        KeInitializeTimer(&m_Timer);
        KeInitializeDpc(&m_Dpc, TimerDpcRoutine, this);
        m_StartQpc.QuadPart = 0;
        m_QpcFreq.QuadPart = 1;
        RtlZeroMemory(m_DpcChunk, sizeof(m_DpcChunk));
    }

    ~COpenA2dpWaveRTStream() {
        StopTimer();
        if (m_BufferVa && m_BufferMdl && m_PortStream) {
            m_PortStream->UnmapAllocatedPages(m_BufferVa, m_BufferMdl);
            m_BufferVa = nullptr;
        }
        if (m_BufferMdl && m_PortStream) {
            m_PortStream->FreePagesFromMdl(m_BufferMdl);
            m_BufferMdl = nullptr;
        }
        if (m_PortStream) {
            m_PortStream->Release();
            m_PortStream = nullptr;
        }
    }

    // IUnknown
    STDMETHODIMP_(NTSTATUS) QueryInterface(_In_ REFIID InterfaceId, _Out_ PVOID* Interface) override {
        if (!Interface) return STATUS_INVALID_PARAMETER;
        if (IsEqualGUIDAligned(InterfaceId, IID_IUnknown) ||
            IsEqualGUIDAligned(InterfaceId, IID_IMiniportWaveRTStream)) {
            *Interface = static_cast<IMiniportWaveRTStream*>(this);
            AddRef();
            return STATUS_SUCCESS;
        }
        *Interface = nullptr;
        return STATUS_INVALID_PARAMETER;
    }

    STDMETHODIMP_(ULONG) AddRef() override {
        return static_cast<ULONG>(InterlockedIncrement(&m_RefCount));
    }

    STDMETHODIMP_(ULONG) Release() override {
        LONG count = InterlockedDecrement(&m_RefCount);
        if (count == 0) {
            delete this;
        }
        return static_cast<ULONG>(count);
    }

    // IMiniportWaveRTStream
    STDMETHODIMP_(NTSTATUS) SetFormat(_In_ PKSDATAFORMAT DataFormat) override {
        if (!DataFormat || DataFormat->FormatSize < sizeof(KSDATAFORMAT_WAVEFORMATEX)) {
            return STATUS_INVALID_PARAMETER;
        }
        auto* wf = reinterpret_cast<PKSDATAFORMAT_WAVEFORMATEX>(DataFormat);
        if (wf->WaveFormatEx.wFormatTag != WAVE_FORMAT_PCM &&
            wf->WaveFormatEx.wFormatTag != WAVE_FORMAT_EXTENSIBLE) {
            return STATUS_NOT_SUPPORTED;
        }
        if (!IsSupportedSampleRate(wf->WaveFormatEx.nSamplesPerSec) ||
            wf->WaveFormatEx.nChannels != OPENA2DP_CHANNELS ||
            wf->WaveFormatEx.wBitsPerSample != OPENA2DP_BITS_PER_SAMPLE) {
            return STATUS_NOT_SUPPORTED;
        }

        ULONG rate = wf->WaveFormatEx.nSamplesPerSec;
        KIRQL irql;
        KeAcquireSpinLock(&m_PosLock, &irql);
        m_SampleRate = rate;
        m_BytesPerSec = rate * OPENA2DP_BLOCK_ALIGN;
        m_10MsBytes = Calc10MsBytes(rate);
        KeReleaseSpinLock(&m_PosLock, irql);

        RingResetOnRateChange(rate);
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) SetState(_In_ KSSTATE State) override {
        if (State == KSSTATE_RUN) {
            if (m_State != KSSTATE_RUN) {
                KIRQL irql;
                KeAcquireSpinLock(&m_PosLock, &irql);
                m_StartQpc = KeQueryPerformanceCounter(&m_QpcFreq);
                if (m_QpcFreq.QuadPart <= 0) m_QpcFreq.QuadPart = 1;
                m_BasePosition = m_PlayPosition;
                m_State = KSSTATE_RUN;
                ULONG rate = m_SampleRate;
                KeReleaseSpinLock(&m_PosLock, irql);

                RingResetOnRateChange(rate);
                InterlockedExchange(&g_Ring.StreamRunning, 1);
                StartTimer();
            }
        } else {
            StopTimer();
            KIRQL irql;
            KeAcquireSpinLock(&m_PosLock, &irql);
            if (State == KSSTATE_STOP) {
                m_PlayPosition = 0;
                m_BasePosition = 0;
                m_LastReadOffset = 0;
            }
            m_State = State;
            KeReleaseSpinLock(&m_PosLock, irql);
            InterlockedExchange(&g_Ring.StreamRunning, 0);
        }
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) GetPosition(_Out_ PKSAUDIO_POSITION Position) override {
        if (!Position) return STATUS_INVALID_PARAMETER;

        KIRQL irql;
        KeAcquireSpinLock(&m_PosLock, &irql);
        ULONGLONG pos = ComputeCurrentPlayPosLocked();
        ULONG bufSize = m_BufferSize;
        ULONG leadBytes = m_10MsBytes;
        KeReleaseSpinLock(&m_PosLock, irql);

        if (bufSize == 0) {
            Position->PlayOffset = 0;
            Position->WriteOffset = 0;
        } else {
            Position->PlayOffset = pos % bufSize;
            Position->WriteOffset = (pos + leadBytes) % bufSize;
        }
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) AllocateAudioBuffer(
        _In_ ULONG RequestedSize,
        _Out_ PMDL* AudioBufferMdl,
        _Out_ ULONG* ActualSize,
        _Out_ ULONG* OffsetFromFirstPage,
        _Out_ MEMORY_CACHING_TYPE* CacheType
    ) override {
        if (!AudioBufferMdl || !ActualSize || !OffsetFromFirstPage || !CacheType || !m_PortStream) {
            return STATUS_INVALID_PARAMETER;
        }

        ULONG minSize = m_10MsBytes * 2;
        if (minSize < OPENA2DP_BLOCK_ALIGN * 64) {
            minSize = OPENA2DP_BLOCK_ALIGN * 64;
        }
        ULONG size = RequestedSize;
        if (size < minSize) {
            size = minSize;
        }
        // Align up to 4-byte frame boundary
        size = (size + (OPENA2DP_BLOCK_ALIGN - 1)) & ~(OPENA2DP_BLOCK_ALIGN - 1);
        ULONG allocSize = (size + (PAGE_SIZE - 1)) & ~(PAGE_SIZE - 1);

        PHYSICAL_ADDRESS highAddr;
        highAddr.QuadPart = -1;

        PMDL mdl = m_PortStream->AllocatePagesForMdl(highAddr, allocSize);
        if (!mdl) {
            return STATUS_INSUFFICIENT_RESOURCES;
        }

        PVOID va = m_PortStream->MapAllocatedPages(mdl, MmCached);
        if (!va) {
            m_PortStream->FreePagesFromMdl(mdl);
            return STATUS_INSUFFICIENT_RESOURCES;
        }

        RtlZeroMemory(va, allocSize);

        KIRQL irql;
        KeAcquireSpinLock(&m_PosLock, &irql);
        m_BufferMdl = mdl;
        m_BufferVa = static_cast<PUCHAR>(va);
        m_BufferSize = size;
        m_LastReadOffset = 0;
        m_PlayPosition = 0;
        m_BasePosition = 0;
        KeReleaseSpinLock(&m_PosLock, irql);

        *AudioBufferMdl = mdl;
        *ActualSize = size;
        *OffsetFromFirstPage = 0;
        *CacheType = MmCached;
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(VOID) FreeAudioBuffer(_In_opt_ PMDL AudioBufferMdl, _In_ ULONG BufferSize) override {
        UNREFERENCED_PARAMETER(BufferSize);
        StopTimer();

        PUCHAR va = nullptr;
        PMDL mdl = nullptr;

        KIRQL irql;
        KeAcquireSpinLock(&m_PosLock, &irql);
        va = m_BufferVa;
        mdl = m_BufferMdl;
        m_BufferVa = nullptr;
        m_BufferMdl = nullptr;
        m_BufferSize = 0;
        KeReleaseSpinLock(&m_PosLock, irql);

        if (!mdl) mdl = AudioBufferMdl;
        if (va && mdl && m_PortStream) {
            m_PortStream->UnmapAllocatedPages(va, mdl);
        }
        if (mdl && m_PortStream) {
            m_PortStream->FreePagesFromMdl(mdl);
        }
    }

    STDMETHODIMP_(VOID) GetHWLatency(_Out_ KSRTAUDIO_HWLATENCY* hwLatency) override {
        if (hwLatency) {
            hwLatency->FifoSize = m_10MsBytes;
            hwLatency->ChipsetDelay = 0;
            hwLatency->CodecDelay = 0;
        }
    }

    STDMETHODIMP_(NTSTATUS) GetPositionRegister(_Out_ KSRTAUDIO_HWREGISTER* Register) override {
        UNREFERENCED_PARAMETER(Register);
        return STATUS_NOT_SUPPORTED;
    }

    STDMETHODIMP_(NTSTATUS) GetClockRegister(_Out_ KSRTAUDIO_HWREGISTER* Register) override {
        UNREFERENCED_PARAMETER(Register);
        return STATUS_NOT_SUPPORTED;
    }

private:
    ULONGLONG ComputeCurrentPlayPosLocked() {
        if (m_State != KSSTATE_RUN) {
            return m_PlayPosition;
        }
        LARGE_INTEGER now = KeQueryPerformanceCounter(nullptr);
        LONGLONG deltaTicks = now.QuadPart - m_StartQpc.QuadPart;
        if (deltaTicks < 0) deltaTicks = 0;
        ULONGLONG deltaBytes = (static_cast<ULONGLONG>(deltaTicks) * m_BytesPerSec) /
                               static_cast<ULONGLONG>(m_QpcFreq.QuadPart);
        deltaBytes &= ~static_cast<ULONGLONG>(OPENA2DP_BLOCK_ALIGN - 1);
        m_PlayPosition = m_BasePosition + deltaBytes;
        return m_PlayPosition;
    }

    VOID StartTimer() {
        if (!m_TimerActive) {
            LARGE_INTEGER due;
            due.QuadPart = -100000LL; // 10 ms
            m_TimerActive = TRUE;
            KeSetTimerEx(&m_Timer, due, 10, &m_Dpc);
        }
    }

    VOID StopTimer() {
        if (m_TimerActive) {
            m_TimerActive = FALSE;
            KeCancelTimer(&m_Timer);
            if (KeGetCurrentIrql() == PASSIVE_LEVEL) {
                KeFlushQueuedDpcs();
            }
        }
    }

    static VOID TimerDpcRoutine(
        _In_ PKDPC Dpc,
        _In_opt_ PVOID DeferredContext,
        _In_opt_ PVOID SystemArgument1,
        _In_opt_ PVOID SystemArgument2
    ) {
        UNREFERENCED_PARAMETER(Dpc);
        UNREFERENCED_PARAMETER(SystemArgument1);
        UNREFERENCED_PARAMETER(SystemArgument2);
        auto* self = static_cast<COpenA2dpWaveRTStream*>(DeferredContext);
        if (self) {
            self->DrainCyclicBuffer();
        }
    }

    VOID DrainCyclicBuffer() {
        ULONG copied = 0;

        KIRQL irql;
        KeAcquireSpinLock(&m_PosLock, &irql);
        if (m_State == KSSTATE_RUN && m_BufferVa && m_BufferSize > 0) {
            ULONGLONG curPos = ComputeCurrentPlayPosLocked();
            ULONG curOff = static_cast<ULONG>(curPos % m_BufferSize);
            ULONG delta = (curOff >= m_LastReadOffset)
                              ? (curOff - m_LastReadOffset)
                              : (m_BufferSize - m_LastReadOffset + curOff);
            ULONG maxChunk = sizeof(m_DpcChunk);
            if (delta > maxChunk) {
                // Skip ahead if DPC was delayed > 40 ms
                m_LastReadOffset = (curOff + m_BufferSize - maxChunk) % m_BufferSize;
                delta = maxChunk;
            }
            if (delta > 0) {
                ULONG first = m_BufferSize - m_LastReadOffset;
                if (first > delta) first = delta;
                RtlCopyMemory(m_DpcChunk, m_BufferVa + m_LastReadOffset, first);
                if (delta > first) {
                    RtlCopyMemory(m_DpcChunk + first, m_BufferVa, delta - first);
                }
                m_LastReadOffset = curOff;
                copied = delta;
            }
        }
        KeReleaseSpinLock(&m_PosLock, irql);

        if (copied > 0) {
            RingPushPcm(m_DpcChunk, copied);
        }
    }

    volatile LONG     m_RefCount;
    PPORTWAVERTSTREAM m_PortStream;
    KSSTATE           m_State;
    KSPIN_LOCK        m_PosLock;
    ULONG             m_SampleRate;
    ULONG             m_BytesPerSec;
    ULONG             m_10MsBytes;
    PMDL              m_BufferMdl;
    PUCHAR            m_BufferVa;
    ULONG             m_BufferSize;
    ULONG             m_LastReadOffset;
    ULONGLONG         m_PlayPosition;
    ULONGLONG         m_BasePosition;
    LARGE_INTEGER     m_StartQpc;
    LARGE_INTEGER     m_QpcFreq;
    KTIMER            m_Timer;
    KDPC              m_Dpc;
    BOOLEAN           m_TimerActive;
    UCHAR             m_DpcChunk[OPENA2DP_DPC_CHUNK_BYTES];
};

// ============================================================================
// WaveRT Filter Descriptors (44.1 / 48 / 88.2 / 96 kHz, 16-bit Stereo PCM)
// ============================================================================
#define OPENA2DP_DEFINE_PCM_RANGE(Name, RateHz) \
static KSDATARANGE_AUDIO Name = { \
    { \
        sizeof(KSDATARANGE_AUDIO), \
        0, \
        0, \
        0, \
        STATICGUIDOF(KSDATAFORMAT_TYPE_AUDIO), \
        STATICGUIDOF(KSDATAFORMAT_SUBTYPE_PCM), \
        STATICGUIDOF(KSDATAFORMAT_SPECIFIER_WAVEFORMATEX) \
    }, \
    OPENA2DP_CHANNELS, \
    OPENA2DP_BITS_PER_SAMPLE, \
    OPENA2DP_BITS_PER_SAMPLE, \
    (RateHz), \
    (RateHz) \
};

OPENA2DP_DEFINE_PCM_RANGE(g_WavePinDataRange48k, 48000)
OPENA2DP_DEFINE_PCM_RANGE(g_WavePinDataRange44k, 44100)
OPENA2DP_DEFINE_PCM_RANGE(g_WavePinDataRange96k, 96000)
OPENA2DP_DEFINE_PCM_RANGE(g_WavePinDataRange88k, 88200)

static PKSDATARANGE g_WaveHostPinRanges[] = {
    reinterpret_cast<PKSDATARANGE>(&g_WavePinDataRange48k),
    reinterpret_cast<PKSDATARANGE>(&g_WavePinDataRange44k),
    reinterpret_cast<PKSDATARANGE>(&g_WavePinDataRange96k),
    reinterpret_cast<PKSDATARANGE>(&g_WavePinDataRange88k)
};

static KSDATARANGE g_BridgeDataRange = {
    sizeof(KSDATARANGE),
    0,
    0,
    0,
    STATICGUIDOF(KSDATAFORMAT_TYPE_AUDIO),
    STATICGUIDOF(KSDATAFORMAT_SUBTYPE_ANALOG),
    STATICGUIDOF(KSDATAFORMAT_SPECIFIER_NONE)
};

static PKSDATARANGE g_BridgePinRanges[] = {
    &g_BridgeDataRange
};

static PCPIN_DESCRIPTOR g_WavePins[] = {
    // Pin 0: Host Render Sink (allow up to 4 instances so AudioSrv can probe/switch rates live)
    {
        4, 4, 0,
        nullptr,
        {
            0, nullptr, 0, nullptr,
            RTL_NUMBER_OF(g_WaveHostPinRanges), g_WaveHostPinRanges,
            KSPIN_DATAFLOW_IN,
            KSPIN_COMMUNICATION_SINK,
            &KSCATEGORY_AUDIO,
            nullptr,
            0
        }
    },
    // Pin 1: Bridge Out to Topology
    {
        0, 0, 0,
        nullptr,
        {
            0, nullptr, 0, nullptr,
            RTL_NUMBER_OF(g_BridgePinRanges), g_BridgePinRanges,
            KSPIN_DATAFLOW_OUT,
            KSPIN_COMMUNICATION_NONE,
            &KSCATEGORY_AUDIO,
            nullptr,
            0
        }
    }
};

static PCCONNECTION_DESCRIPTOR g_WaveConnections[] = {
    { PCFILTER_NODE, 0, PCFILTER_NODE, 1 }
};

static GUID g_WaveCategories[] = {
    STATICGUIDOF(KSCATEGORY_AUDIO),
    STATICGUIDOF(KSCATEGORY_RENDER),
    STATICGUIDOF(KSCATEGORY_REALTIME)
};

static PCFILTER_DESCRIPTOR g_WaveFilterDescriptor = {
    0,
    nullptr,
    sizeof(PCPIN_DESCRIPTOR),
    RTL_NUMBER_OF(g_WavePins),
    g_WavePins,
    sizeof(PCNODE_DESCRIPTOR),
    0,
    nullptr,
    RTL_NUMBER_OF(g_WaveConnections),
    g_WaveConnections,
    RTL_NUMBER_OF(g_WaveCategories),
    g_WaveCategories
};

// ============================================================================
// WaveRT Miniport Implementation (IMiniportWaveRT)
// ============================================================================
class COpenA2dpWaveRT final : public IMiniportWaveRT {
public:
    COpenA2dpWaveRT() : m_RefCount(1), m_Port(nullptr) {}

    ~COpenA2dpWaveRT() {
        if (m_Port) {
            m_Port->Release();
            m_Port = nullptr;
        }
    }

    STDMETHODIMP_(NTSTATUS) QueryInterface(_In_ REFIID InterfaceId, _Out_ PVOID* Interface) override {
        if (!Interface) return STATUS_INVALID_PARAMETER;
        if (IsEqualGUIDAligned(InterfaceId, IID_IUnknown) ||
            IsEqualGUIDAligned(InterfaceId, IID_IMiniport) ||
            IsEqualGUIDAligned(InterfaceId, IID_IMiniportWaveRT)) {
            *Interface = static_cast<IMiniportWaveRT*>(this);
            AddRef();
            return STATUS_SUCCESS;
        }
        *Interface = nullptr;
        return STATUS_INVALID_PARAMETER;
    }

    STDMETHODIMP_(ULONG) AddRef() override {
        return static_cast<ULONG>(InterlockedIncrement(&m_RefCount));
    }

    STDMETHODIMP_(ULONG) Release() override {
        LONG count = InterlockedDecrement(&m_RefCount);
        if (count == 0) {
            delete this;
        }
        return static_cast<ULONG>(count);
    }

    STDMETHODIMP_(NTSTATUS) GetDescription(_Out_ PPCFILTER_DESCRIPTOR* Description) override {
        if (!Description) return STATUS_INVALID_PARAMETER;
        *Description = &g_WaveFilterDescriptor;
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) DataRangeIntersection(
        _In_ ULONG PinId,
        _In_ PKSDATARANGE DataRange,
        _In_ PKSDATARANGE MatchingDataRange,
        _In_ ULONG OutputBufferLength,
        _Out_writes_bytes_to_opt_(OutputBufferLength, *ResultantFormatLength) PVOID ResultantFormat,
        _Out_ PULONG ResultantFormatLength
    ) override {
        if (PinId != 0 || !ResultantFormatLength || !DataRange || !MatchingDataRange) {
            return STATUS_NOT_IMPLEMENTED;
        }
        if (DataRange->FormatSize < sizeof(KSDATARANGE_AUDIO) ||
            MatchingDataRange->FormatSize < sizeof(KSDATARANGE_AUDIO)) {
            return STATUS_NO_MATCH;
        }

        auto* clientRange = reinterpret_cast<PKSDATARANGE_AUDIO>(DataRange);
        auto* matchRange  = reinterpret_cast<PKSDATARANGE_AUDIO>(MatchingDataRange);

        if (clientRange->MaximumChannels < OPENA2DP_CHANNELS ||
            clientRange->MinimumBitsPerSample > OPENA2DP_BITS_PER_SAMPLE ||
            clientRange->MaximumBitsPerSample < OPENA2DP_BITS_PER_SAMPLE) {
            return STATUS_NO_MATCH;
        }

        ULONG minF = (clientRange->MinimumSampleFrequency > matchRange->MinimumSampleFrequency)
            ? clientRange->MinimumSampleFrequency
            : matchRange->MinimumSampleFrequency;
        ULONG maxF = (clientRange->MaximumSampleFrequency < matchRange->MaximumSampleFrequency)
            ? clientRange->MaximumSampleFrequency
            : matchRange->MaximumSampleFrequency;
        if (minF > maxF) {
            return STATUS_NO_MATCH;
        }

        ULONG chosenRate = maxF;
        if (!IsSupportedSampleRate(chosenRate)) {
            return STATUS_NO_MATCH;
        }

        const ULONG required = sizeof(KSDATAFORMAT_WAVEFORMATEXTENSIBLE);
        *ResultantFormatLength = required;
        if (OutputBufferLength == 0) {
            return STATUS_BUFFER_OVERFLOW;
        }
        if (OutputBufferLength < required || !ResultantFormat) {
            return STATUS_BUFFER_TOO_SMALL;
        }

        auto* out = static_cast<PKSDATAFORMAT_WAVEFORMATEXTENSIBLE>(ResultantFormat);
        RtlZeroMemory(out, required);
        out->DataFormat.FormatSize = required;
        out->DataFormat.MajorFormat = KSDATAFORMAT_TYPE_AUDIO;
        out->DataFormat.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;
        out->DataFormat.Specifier = KSDATAFORMAT_SPECIFIER_WAVEFORMATEX;
        out->WaveFormatExt.Format.wFormatTag = WAVE_FORMAT_EXTENSIBLE;
        out->WaveFormatExt.Format.nChannels = OPENA2DP_CHANNELS;
        out->WaveFormatExt.Format.nSamplesPerSec = chosenRate;
        out->WaveFormatExt.Format.wBitsPerSample = OPENA2DP_BITS_PER_SAMPLE;
        out->WaveFormatExt.Format.nBlockAlign = OPENA2DP_BLOCK_ALIGN;
        out->WaveFormatExt.Format.nAvgBytesPerSec = chosenRate * OPENA2DP_BLOCK_ALIGN;
        out->WaveFormatExt.Format.cbSize = sizeof(WAVEFORMATEXTENSIBLE) - sizeof(WAVEFORMATEX);
        out->WaveFormatExt.Samples.wValidBitsPerSample = OPENA2DP_BITS_PER_SAMPLE;
        out->WaveFormatExt.dwChannelMask = KSAUDIO_SPEAKER_STEREO;
        out->WaveFormatExt.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) Init(
        _In_ PUNKNOWN UnknownAdapter,
        _In_ PRESOURCELIST ResourceList,
        _In_ PPORTWAVERT Port
    ) override {
        UNREFERENCED_PARAMETER(UnknownAdapter);
        UNREFERENCED_PARAMETER(ResourceList);
        if (!Port) return STATUS_INVALID_PARAMETER;
        m_Port = Port;
        m_Port->AddRef();
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) NewStream(
        _Out_ PMINIPORTWAVERTSTREAM* Stream,
        _In_ PPORTWAVERTSTREAM PortStream,
        _In_ ULONG Pin,
        _In_ BOOLEAN Capture,
        _In_ PKSDATAFORMAT DataFormat
    ) override {
        if (!Stream || !PortStream || Capture || Pin != 0) {
            return STATUS_INVALID_PARAMETER;
        }
        auto* s = new COpenA2dpWaveRTStream(PortStream);
        if (!s) {
            return STATUS_INSUFFICIENT_RESOURCES;
        }
        NTSTATUS status = s->SetFormat(DataFormat);
        if (!NT_SUCCESS(status)) {
            s->Release();
            return status;
        }
        *Stream = s;
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) GetDeviceDescription(_Out_ PDEVICE_DESCRIPTION DeviceDescription) override {
        if (!DeviceDescription) return STATUS_INVALID_PARAMETER;
        RtlZeroMemory(DeviceDescription, sizeof(DEVICE_DESCRIPTION));
        DeviceDescription->Version = DEVICE_DESCRIPTION_VERSION;
        DeviceDescription->Master = TRUE;
        DeviceDescription->ScatterGather = TRUE;
        DeviceDescription->Dma32BitAddresses = TRUE;
        DeviceDescription->Dma64BitAddresses = TRUE;
        DeviceDescription->InterfaceType = Internal;
        DeviceDescription->MaximumLength = 0x10000;
        return STATUS_SUCCESS;
    }

private:
    volatile LONG m_RefCount;
    PPORTWAVERT   m_Port;
};

// ============================================================================
// Topology Miniport Implementation (IMiniportTopology)
// ============================================================================
static PCPIN_DESCRIPTOR g_TopoPins[] = {
    // Pin 0: Bridge In from WaveRT
    {
        0, 0, 0,
        nullptr,
        {
            0, nullptr, 0, nullptr,
            RTL_NUMBER_OF(g_BridgePinRanges), g_BridgePinRanges,
            KSPIN_DATAFLOW_IN,
            KSPIN_COMMUNICATION_NONE,
            &KSCATEGORY_AUDIO,
            nullptr,
            0
        }
    },
    // Pin 1: Headphones Endpoint Bridge Out
    {
        0, 0, 0,
        nullptr,
        {
            0, nullptr, 0, nullptr,
            RTL_NUMBER_OF(g_BridgePinRanges), g_BridgePinRanges,
            KSPIN_DATAFLOW_OUT,
            KSPIN_COMMUNICATION_NONE,
            &KSNODETYPE_HEADPHONES,
            nullptr,
            0
        }
    }
};

// Hardware Volume (-96 dB .. 0 dB, 0.5 dB step) & Mute state (handled in hardware via AVRCP)
static LONG    g_HwVolumeLevel[2] = { 0, 0 }; // 0 dB = full scale (1/65536 dB units)
static BOOLEAN g_HwMute = FALSE;

static NTSTATUS PropertyHandler_Volume(_In_ PPCPROPERTY_REQUEST PropertyRequest) {
    if (!PropertyRequest) return STATUS_INVALID_PARAMETER;

    if (PropertyRequest->Verb & KSPROPERTY_TYPE_BASICSUPPORT) {
        const ULONG needed = sizeof(KSPROPERTY_DESCRIPTION) +
                             sizeof(KSPROPERTY_MEMBERSHEADER) +
                             2 * sizeof(KSPROPERTY_STEPPING_LONG);
        if (PropertyRequest->ValueSize == sizeof(ULONG) && PropertyRequest->Value) {
            *static_cast<PULONG>(PropertyRequest->Value) =
                KSPROPERTY_TYPE_GET | KSPROPERTY_TYPE_SET | KSPROPERTY_TYPE_BASICSUPPORT;
            return STATUS_SUCCESS;
        }
        if (PropertyRequest->ValueSize >= sizeof(KSPROPERTY_DESCRIPTION) && PropertyRequest->Value) {
            auto* desc = static_cast<PKSPROPERTY_DESCRIPTION>(PropertyRequest->Value);
            RtlZeroMemory(desc, PropertyRequest->ValueSize);
            desc->AccessFlags = KSPROPERTY_TYPE_GET | KSPROPERTY_TYPE_SET | KSPROPERTY_TYPE_BASICSUPPORT;
            desc->DescriptionSize = needed;
            desc->PropTypeSet.Set = KSPROPTYPESETID_General;
            desc->PropTypeSet.Id = VT_I4;
            desc->PropTypeSet.Flags = 0;
            desc->MembersListCount = 1;
            desc->Reserved = 0;

            if (PropertyRequest->ValueSize >= needed) {
                auto* hdr = reinterpret_cast<PKSPROPERTY_MEMBERSHEADER>(desc + 1);
                hdr->MembersFlags = KSPROPERTY_MEMBER_STEPPEDRANGES;
                hdr->MembersSize = sizeof(KSPROPERTY_STEPPING_LONG);
                hdr->MembersCount = 2;
                hdr->Flags = KSPROPERTY_MEMBER_FLAG_BASICSUPPORT_MULTICHANNEL |
                             KSPROPERTY_MEMBER_FLAG_BASICSUPPORT_UNIFORM;

                auto* range = reinterpret_cast<PKSPROPERTY_STEPPING_LONG>(hdr + 1);
                for (ULONG i = 0; i < 2; ++i) {
                    range[i].SteppingDelta = 0x00008000;      // 0.5 dB
                    range[i].Reserved = 0;
                    range[i].Bounds.SignedMinimum = -96 * 65536; // -96 dB
                    range[i].Bounds.SignedMaximum = 0;           //   0 dB
                }
                PropertyRequest->ValueSize = needed;
            } else {
                PropertyRequest->ValueSize = sizeof(KSPROPERTY_DESCRIPTION);
            }
            return STATUS_SUCCESS;
        }
        PropertyRequest->ValueSize = needed;
        return STATUS_BUFFER_TOO_SMALL;
    }

    if (PropertyRequest->ValueSize < sizeof(LONG) || !PropertyRequest->Value) {
        return STATUS_BUFFER_TOO_SMALL;
    }

    LONG ch = 0;
    if (PropertyRequest->InstanceSize >= sizeof(LONG) && PropertyRequest->Instance) {
        ch = *static_cast<PLONG>(PropertyRequest->Instance);
    }
    if (ch < 0 || ch > 1) ch = 0;

    if (PropertyRequest->Verb & KSPROPERTY_TYPE_GET) {
        *static_cast<PLONG>(PropertyRequest->Value) = g_HwVolumeLevel[ch];
        PropertyRequest->ValueSize = sizeof(LONG);
        return STATUS_SUCCESS;
    }
    if (PropertyRequest->Verb & KSPROPERTY_TYPE_SET) {
        LONG val = *static_cast<PLONG>(PropertyRequest->Value);
        if (val < -96 * 65536) val = -96 * 65536;
        if (val > 0) val = 0;
        g_HwVolumeLevel[0] = val;
        g_HwVolumeLevel[1] = val;
        return STATUS_SUCCESS;
    }
    return STATUS_INVALID_DEVICE_REQUEST;
}

static NTSTATUS PropertyHandler_Mute(_In_ PPCPROPERTY_REQUEST PropertyRequest) {
    if (!PropertyRequest) return STATUS_INVALID_PARAMETER;

    if (PropertyRequest->Verb & KSPROPERTY_TYPE_BASICSUPPORT) {
        if (PropertyRequest->ValueSize >= sizeof(ULONG) && PropertyRequest->Value) {
            *static_cast<PULONG>(PropertyRequest->Value) =
                KSPROPERTY_TYPE_GET | KSPROPERTY_TYPE_SET | KSPROPERTY_TYPE_BASICSUPPORT;
            PropertyRequest->ValueSize = sizeof(ULONG);
            return STATUS_SUCCESS;
        }
        return STATUS_BUFFER_TOO_SMALL;
    }

    if (PropertyRequest->ValueSize < sizeof(BOOL) || !PropertyRequest->Value) {
        return STATUS_BUFFER_TOO_SMALL;
    }

    if (PropertyRequest->Verb & KSPROPERTY_TYPE_GET) {
        *static_cast<PBOOL>(PropertyRequest->Value) = g_HwMute ? TRUE : FALSE;
        PropertyRequest->ValueSize = sizeof(BOOL);
        return STATUS_SUCCESS;
    }
    if (PropertyRequest->Verb & KSPROPERTY_TYPE_SET) {
        g_HwMute = (*static_cast<PBOOL>(PropertyRequest->Value) != FALSE);
        return STATUS_SUCCESS;
    }
    return STATUS_INVALID_DEVICE_REQUEST;
}

static PCPROPERTY_ITEM g_VolumeProperties[] = {
    {
        &KSPROPSETID_Audio,
        KSPROPERTY_AUDIO_VOLUMELEVEL,
        KSPROPERTY_TYPE_GET | KSPROPERTY_TYPE_SET | KSPROPERTY_TYPE_BASICSUPPORT,
        PropertyHandler_Volume
    }
};

static PCAUTOMATION_TABLE g_VolumeAutomation = {
    sizeof(PCPROPERTY_ITEM),
    RTL_NUMBER_OF(g_VolumeProperties),
    g_VolumeProperties,
    0, 0, nullptr,
    0, 0, nullptr,
    0
};

static PCPROPERTY_ITEM g_MuteProperties[] = {
    {
        &KSPROPSETID_Audio,
        KSPROPERTY_AUDIO_MUTE,
        KSPROPERTY_TYPE_GET | KSPROPERTY_TYPE_SET | KSPROPERTY_TYPE_BASICSUPPORT,
        PropertyHandler_Mute
    }
};

static PCAUTOMATION_TABLE g_MuteAutomation = {
    sizeof(PCPROPERTY_ITEM),
    RTL_NUMBER_OF(g_MuteProperties),
    g_MuteProperties,
    0, 0, nullptr,
    0, 0, nullptr,
    0
};

static PCNODE_DESCRIPTOR g_TopoNodes[] = {
    // Node 0: Hardware Volume (delegates scaling to Bluetooth AVRCP)
    {
        0,
        &g_VolumeAutomation,
        &KSNODETYPE_VOLUME,
        nullptr
    },
    // Node 1: Hardware Mute
    {
        0,
        &g_MuteAutomation,
        &KSNODETYPE_MUTE,
        nullptr
    }
};

static PCCONNECTION_DESCRIPTOR g_TopoConnections[] = {
    { PCFILTER_NODE, 0, 0, 1 },             // Bridge In -> Volume In
    { 0, 0, 1, 1 },                         // Volume Out -> Mute In
    { 1, 0, PCFILTER_NODE, 1 }              // Mute Out -> Headphones Out
};

static GUID g_TopoCategories[] = {
    STATICGUIDOF(KSCATEGORY_AUDIO),
    STATICGUIDOF(KSCATEGORY_TOPOLOGY)
};

static PCFILTER_DESCRIPTOR g_TopoFilterDescriptor = {
    0,
    nullptr,
    sizeof(PCPIN_DESCRIPTOR),
    RTL_NUMBER_OF(g_TopoPins),
    g_TopoPins,
    sizeof(PCNODE_DESCRIPTOR),
    RTL_NUMBER_OF(g_TopoNodes),
    g_TopoNodes,
    RTL_NUMBER_OF(g_TopoConnections),
    g_TopoConnections,
    RTL_NUMBER_OF(g_TopoCategories),
    g_TopoCategories
};

class COpenA2dpTopology final : public IMiniportTopology {
public:
    COpenA2dpTopology() : m_RefCount(1), m_Port(nullptr) {}

    ~COpenA2dpTopology() {
        if (m_Port) {
            m_Port->Release();
            m_Port = nullptr;
        }
    }

    STDMETHODIMP_(NTSTATUS) QueryInterface(_In_ REFIID InterfaceId, _Out_ PVOID* Interface) override {
        if (!Interface) return STATUS_INVALID_PARAMETER;
        if (IsEqualGUIDAligned(InterfaceId, IID_IUnknown) ||
            IsEqualGUIDAligned(InterfaceId, IID_IMiniport) ||
            IsEqualGUIDAligned(InterfaceId, IID_IMiniportTopology)) {
            *Interface = static_cast<IMiniportTopology*>(this);
            AddRef();
            return STATUS_SUCCESS;
        }
        *Interface = nullptr;
        return STATUS_INVALID_PARAMETER;
    }

    STDMETHODIMP_(ULONG) AddRef() override {
        return static_cast<ULONG>(InterlockedIncrement(&m_RefCount));
    }

    STDMETHODIMP_(ULONG) Release() override {
        LONG count = InterlockedDecrement(&m_RefCount);
        if (count == 0) {
            delete this;
        }
        return static_cast<ULONG>(count);
    }

    STDMETHODIMP_(NTSTATUS) GetDescription(_Out_ PPCFILTER_DESCRIPTOR* Description) override {
        if (!Description) return STATUS_INVALID_PARAMETER;
        *Description = &g_TopoFilterDescriptor;
        return STATUS_SUCCESS;
    }

    STDMETHODIMP_(NTSTATUS) DataRangeIntersection(
        _In_ ULONG PinId,
        _In_ PKSDATARANGE DataRange,
        _In_ PKSDATARANGE MatchingDataRange,
        _In_ ULONG OutputBufferLength,
        _Out_writes_bytes_to_opt_(OutputBufferLength, *ResultantFormatLength) PVOID ResultantFormat,
        _Out_ PULONG ResultantFormatLength
    ) override {
        UNREFERENCED_PARAMETER(PinId);
        UNREFERENCED_PARAMETER(DataRange);
        UNREFERENCED_PARAMETER(MatchingDataRange);
        UNREFERENCED_PARAMETER(OutputBufferLength);
        UNREFERENCED_PARAMETER(ResultantFormat);
        UNREFERENCED_PARAMETER(ResultantFormatLength);
        return STATUS_NOT_IMPLEMENTED;
    }

    STDMETHODIMP_(NTSTATUS) Init(
        _In_ PUNKNOWN UnknownAdapter,
        _In_ PRESOURCELIST ResourceList,
        _In_ PPORTTOPOLOGY Port
    ) override {
        UNREFERENCED_PARAMETER(UnknownAdapter);
        UNREFERENCED_PARAMETER(ResourceList);
        if (!Port) return STATUS_INVALID_PARAMETER;
        m_Port = Port;
        m_Port->AddRef();
        return STATUS_SUCCESS;
    }

private:
    volatile LONG m_RefCount;
    PPORTTOPOLOGY m_Port;
};

// ============================================================================
// PortCls Adapter StartDevice / AddDevice
// ============================================================================
static NTSTATUS OpenA2dpAudioStartDevice(
    _In_ PDEVICE_OBJECT DeviceObject,
    _In_ PIRP Irp,
    _In_ PRESOURCELIST ResourceList
) {
    PPORT portWave = nullptr;
    PPORT portTopo = nullptr;
    COpenA2dpWaveRT* miniWave = nullptr;
    COpenA2dpTopology* miniTopo = nullptr;

    NTSTATUS status = PcNewPort(&portWave, CLSID_PortWaveRT);
    if (!NT_SUCCESS(status)) goto Cleanup;

    miniWave = new COpenA2dpWaveRT();
    if (!miniWave) {
        status = STATUS_INSUFFICIENT_RESOURCES;
        goto Cleanup;
    }

    status = portWave->Init(DeviceObject, Irp, miniWave, nullptr, ResourceList);
    if (!NT_SUCCESS(status)) goto Cleanup;

    status = PcRegisterSubdevice(DeviceObject, L"Wave", portWave);
    if (!NT_SUCCESS(status)) goto Cleanup;

    status = PcNewPort(&portTopo, CLSID_PortTopology);
    if (!NT_SUCCESS(status)) goto Cleanup;

    miniTopo = new COpenA2dpTopology();
    if (!miniTopo) {
        status = STATUS_INSUFFICIENT_RESOURCES;
        goto Cleanup;
    }

    status = portTopo->Init(DeviceObject, Irp, miniTopo, nullptr, ResourceList);
    if (!NT_SUCCESS(status)) goto Cleanup;

    status = PcRegisterSubdevice(DeviceObject, L"Topology", portTopo);
    if (!NT_SUCCESS(status)) goto Cleanup;

    // Connect WaveRT Pin 1 -> Topology Pin 0 so Windows Audio Engine builds the render endpoint
    status = PcRegisterPhysicalConnection(DeviceObject, portWave, 1, portTopo, 0);

Cleanup:
    if (miniTopo) miniTopo->Release();
    if (portTopo) portTopo->Release();
    if (miniWave) miniWave->Release();
    if (portWave) portWave->Release();
    return status;
}

static NTSTATUS OpenA2dpAudioAddDevice(
    _In_ PDRIVER_OBJECT DriverObject,
    _In_ PDEVICE_OBJECT PhysicalDeviceObject
) {
    return PcAddAdapterDevice(
        DriverObject,
        PhysicalDeviceObject,
        OpenA2dpAudioStartDevice,
        2,
        0
    );
}

// ============================================================================
// Control Device IRP Interception (\\.\OpenA2dpAudio) + PortCls Forwarding
// ============================================================================
static NTSTATUS DispatchCreate(_In_ PDEVICE_OBJECT DeviceObject, _In_ PIRP Irp) {
    if (DeviceObject == g_ControlDevice) {
        Irp->IoStatus.Status = STATUS_SUCCESS;
        Irp->IoStatus.Information = 0;
        IoCompleteRequest(Irp, IO_NO_INCREMENT);
        return STATUS_SUCCESS;
    }
    return g_OrigCreate(DeviceObject, Irp);
}

static NTSTATUS DispatchClose(_In_ PDEVICE_OBJECT DeviceObject, _In_ PIRP Irp) {
    if (DeviceObject == g_ControlDevice) {
        Irp->IoStatus.Status = STATUS_SUCCESS;
        Irp->IoStatus.Information = 0;
        IoCompleteRequest(Irp, IO_NO_INCREMENT);
        return STATUS_SUCCESS;
    }
    return g_OrigClose(DeviceObject, Irp);
}

static NTSTATUS DispatchDeviceControl(_In_ PDEVICE_OBJECT DeviceObject, _In_ PIRP Irp) {
    if (DeviceObject != g_ControlDevice) {
        return g_OrigDeviceControl(DeviceObject, Irp);
    }

    PIO_STACK_LOCATION irpSp = IoGetCurrentIrpStackLocation(Irp);
    ULONG code = irpSp->Parameters.DeviceIoControl.IoControlCode;
    ULONG inLen = irpSp->Parameters.DeviceIoControl.InputBufferLength;
    ULONG outLen = irpSp->Parameters.DeviceIoControl.OutputBufferLength;
    NTSTATUS status = STATUS_INVALID_DEVICE_REQUEST;
    ULONG_PTR info = 0;

    if (code == IOCTL_OPENA2DP_READ_PCM) {
        if (inLen < sizeof(OPENA2DP_PCM_READ_REQ) || outLen < sizeof(OPENA2DP_PCM_READ_RESP)) {
            status = STATUS_BUFFER_TOO_SMALL;
        } else {
            auto* req = static_cast<POPENA2DP_PCM_READ_REQ>(Irp->AssociatedIrp.SystemBuffer);
            auto* resp = static_cast<POPENA2DP_PCM_READ_RESP>(Irp->AssociatedIrp.SystemBuffer);
            status = RingReadPcm(req, resp);
            if (NT_SUCCESS(status)) {
                info = sizeof(OPENA2DP_PCM_READ_RESP);
            }
        }
    }

    Irp->IoStatus.Status = status;
    Irp->IoStatus.Information = info;
    IoCompleteRequest(Irp, IO_NO_INCREMENT);
    return status;
}

static VOID DispatchUnload(_In_ PDRIVER_OBJECT DriverObject) {
    if (g_ControlDevice) {
        UNICODE_STRING symLink;
        RtlInitUnicodeString(&symLink, CONTROL_SYMLINK_NAME);
        IoDeleteSymbolicLink(&symLink);
        IoDeleteDevice(g_ControlDevice);
        g_ControlDevice = nullptr;
    }
    if (g_OrigUnload) {
        g_OrigUnload(DriverObject);
    }
}

extern "C" NTSTATUS DriverEntry(
    _In_ PDRIVER_OBJECT DriverObject,
    _In_ PUNICODE_STRING RegistryPath
) {
    RtlZeroMemory(&g_Ring, sizeof(g_Ring));
    g_Ring.SampleRateHz = OPENA2DP_DEFAULT_RATE;
    KeInitializeSpinLock(&g_Ring.Lock);
    KeInitializeEvent(&g_Ring.DataEvent, SynchronizationEvent, FALSE);

    NTSTATUS status = PcInitializeAdapterDriver(
        DriverObject,
        RegistryPath,
        reinterpret_cast<PDRIVER_ADD_DEVICE>(OpenA2dpAudioAddDevice)
    );
    if (!NT_SUCCESS(status)) {
        return status;
    }

    // Hook IRP_MJ_CREATE / CLOSE / DEVICE_CONTROL for \\.\OpenA2dpAudio
    g_OrigCreate = DriverObject->MajorFunction[IRP_MJ_CREATE];
    g_OrigClose = DriverObject->MajorFunction[IRP_MJ_CLOSE];
    g_OrigDeviceControl = DriverObject->MajorFunction[IRP_MJ_DEVICE_CONTROL];
    g_OrigUnload = DriverObject->DriverUnload;

    DriverObject->MajorFunction[IRP_MJ_CREATE] = DispatchCreate;
    DriverObject->MajorFunction[IRP_MJ_CLOSE] = DispatchClose;
    DriverObject->MajorFunction[IRP_MJ_DEVICE_CONTROL] = DispatchDeviceControl;
    DriverObject->DriverUnload = DispatchUnload;

    UNICODE_STRING devName;
    UNICODE_STRING symLink;
    RtlInitUnicodeString(&devName, CONTROL_DEVICE_NAME);
    RtlInitUnicodeString(&symLink, CONTROL_SYMLINK_NAME);

    status = IoCreateDevice(
        DriverObject,
        0,
        &devName,
        FILE_DEVICE_OPENA2DP,
        FILE_DEVICE_SECURE_OPEN,
        FALSE,
        &g_ControlDevice
    );
    if (NT_SUCCESS(status)) {
        g_ControlDevice->Flags |= DO_BUFFERED_IO;
        status = IoCreateSymbolicLink(&symLink, &devName);
        if (!NT_SUCCESS(status)) {
            IoDeleteDevice(g_ControlDevice);
            g_ControlDevice = nullptr;
            return status;
        }
        g_ControlDevice->Flags &= ~DO_DEVICE_INITIALIZING;
    }

    return status;
}
