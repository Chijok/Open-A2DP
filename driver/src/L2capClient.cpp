// OpenA2DP L2CAP Client (PSM 0x0019 / AVDTP) — includes v0.5.2 METHOD_BUFFERED & WDF timeout fixes
#include "driver_internal.h"

static VOID L2capIndicationCallback(
    _In_ PVOID Context,
    _In_ INDICATION_CODE Indication,
    _In_ PINDICATION_PARAMETERS Parameters
) {
    UNREFERENCED_PARAMETER(Context);
    UNREFERENCED_PARAMETER(Indication);
    UNREFERENCED_PARAMETER(Parameters);
}

static NTSTATUS SubmitBrbSync(_In_ WDFIOTARGET IoTarget, _In_ PBRB Brb, _In_ ULONG TimeoutMs) {
    WDF_MEMORY_DESCRIPTOR memDesc;
    WDF_MEMORY_DESCRIPTOR_INIT_BUFFER(&memDesc, Brb, Brb->BrbHeader.Length);

    WDF_REQUEST_SEND_OPTIONS sendOpts;
    PWDF_REQUEST_SEND_OPTIONS pOpts = nullptr;
    if (TimeoutMs > 0) {
        WDF_REQUEST_SEND_OPTIONS_INIT(&sendOpts, 0);
        WDF_REQUEST_SEND_OPTIONS_SET_TIMEOUT(&sendOpts, WDF_REL_TIMEOUT_IN_MS(TimeoutMs));
        pOpts = &sendOpts;
    }

    return WdfIoTargetSendInternalIoctlOthersSynchronously(
        IoTarget,
        nullptr,
        IOCTL_INTERNAL_BTH_SUBMIT_BRB,
        &memDesc,
        nullptr,
        nullptr,
        pOpts,
        nullptr
    );
}

NTSTATUS OpenA2dpQueryRemoteDeviceInfo(_In_ WDFDEVICE Device) {
    auto* ctx = GetDeviceContext(Device);
    BTH_DEVICE_INFO devInfo = {};
    WDF_MEMORY_DESCRIPTOR outDesc;
    WDF_MEMORY_DESCRIPTOR_INIT_BUFFER(&outDesc, &devInfo, sizeof(devInfo));

    NTSTATUS status = WdfIoTargetSendInternalIoctlSynchronously(
        ctx->IoTarget,
        nullptr,
        IOCTL_INTERNAL_BTHENUM_GET_DEVINFO,
        nullptr,
        &outDesc,
        nullptr,
        nullptr
    );
    if (NT_SUCCESS(status)) {
        ctx->RemoteAddress = devInfo.address;
        RtlZeroMemory(ctx->RemoteName, sizeof(ctx->RemoteName));
        RtlCopyMemory(ctx->RemoteName, devInfo.name, min(sizeof(ctx->RemoteName) - 1, sizeof(devInfo.name)));
    }
    return status;
}

static VOID TrackChannel(_In_ PDEVICE_CONTEXT Ctx, _In_ L2CAP_CHANNEL_HANDLE Handle) {
    WdfSpinLockAcquire(Ctx->ChannelLock);
    for (int i = 0; i < OPENA2DP_MAX_CHANNELS; ++i) {
        if (Ctx->OpenChannels[i] == nullptr) {
            Ctx->OpenChannels[i] = Handle;
            break;
        }
    }
    WdfSpinLockRelease(Ctx->ChannelLock);
}

static VOID UntrackChannel(_In_ PDEVICE_CONTEXT Ctx, _In_ L2CAP_CHANNEL_HANDLE Handle) {
    WdfSpinLockAcquire(Ctx->ChannelLock);
    for (int i = 0; i < OPENA2DP_MAX_CHANNELS; ++i) {
        if (Ctx->OpenChannels[i] == Handle) {
            Ctx->OpenChannels[i] = nullptr;
            break;
        }
    }
    WdfSpinLockRelease(Ctx->ChannelLock);
}

NTSTATUS OpenA2dpOpenL2capChannel(
    _In_ WDFDEVICE Device,
    _In_ POPENA2DP_L2CAP_OPEN_REQ Request,
    _Out_ POPENA2DP_L2CAP_OPEN_RESP Response
) {
    auto* ctx = GetDeviceContext(Device);

    // Copy inputs BEFORE touching Response (METHOD_BUFFERED aliases both buffers)
    BTH_ADDR addr = Request->BtAddress != 0 ? Request->BtAddress : ctx->RemoteAddress;
    USHORT psm = Request->Psm != 0 ? Request->Psm : 0x0019;
    USHORT preferredMtu = Request->OutMtu >= L2CAP_MIN_MTU ? Request->OutMtu : L2CAP_DEFAULT_MTU;

    RtlZeroMemory(Response, sizeof(*Response));

    if (!ctx->BthInterfaceReady) {
        Response->NtStatus = static_cast<int>(STATUS_DEVICE_NOT_READY);
        return STATUS_DEVICE_NOT_READY;
    }

    if (addr == 0) {
        Response->NtStatus = static_cast<int>(STATUS_INVALID_PARAMETER);
        return STATUS_INVALID_PARAMETER;
    }

    auto* brb = reinterpret_cast<struct _BRB_L2CA_OPEN_CHANNEL*>(
        ctx->BthInterface.BthAllocateBrb(BRB_L2CA_OPEN_CHANNEL, OPENA2DP_POOL_TAG)
    );
    if (!brb) {
        Response->NtStatus = static_cast<int>(STATUS_INSUFFICIENT_RESOURCES);
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    brb->BtAddress = addr;
    brb->Psm = psm;
    brb->ChannelFlags = CF_ROLE_EITHER;

    brb->ConfigOut.Flags = CFG_MTU;
    brb->ConfigOut.Mtu.Min = L2CAP_MIN_MTU;
    brb->ConfigOut.Mtu.Max = L2CAP_MAX_MTU;
    brb->ConfigOut.Mtu.Preferred = preferredMtu;
    brb->ConfigIn.Flags = 0;

    brb->IncomingQueueDepth = 32;
    brb->Callback = L2capIndicationCallback;
    brb->CallbackContext = Device;
    brb->CallbackFlags = CALLBACK_DISCONNECT;
    brb->ReferenceObject = WdfDeviceWdmGetDeviceObject(Device);

    NTSTATUS status = SubmitBrbSync(ctx->IoTarget, reinterpret_cast<PBRB>(brb), 5000);
    Response->NtStatus = static_cast<int>(status);
    if (NT_SUCCESS(status)) {
        TrackChannel(ctx, brb->ChannelHandle);
        Response->ChannelHandle = reinterpret_cast<unsigned __int64>(brb->ChannelHandle);
        Response->NegotiatedOutMtu = brb->OutResults.Params.Mtu;
        Response->NegotiatedInMtu = brb->InResults.Params.Mtu;
    } else {
        Response->L2capResponse = brb->Response;
        Response->L2capResponseStatus = brb->ResponseStatus;
    }

    ctx->BthInterface.BthFreeBrb(reinterpret_cast<PBRB>(brb));
    return status;
}

NTSTATUS OpenA2dpCloseL2capChannel(
    _In_ WDFDEVICE Device,
    _In_ L2CAP_CHANNEL_HANDLE ChannelHandle
) {
    auto* ctx = GetDeviceContext(Device);
    if (!ctx->BthInterfaceReady || ChannelHandle == nullptr) {
        return STATUS_INVALID_PARAMETER;
    }

    auto* brb = reinterpret_cast<struct _BRB_L2CA_CLOSE_CHANNEL*>(
        ctx->BthInterface.BthAllocateBrb(BRB_L2CA_CLOSE_CHANNEL, OPENA2DP_POOL_TAG)
    );
    if (!brb) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    brb->BtAddress = ctx->RemoteAddress;
    brb->ChannelHandle = ChannelHandle;

    NTSTATUS status = SubmitBrbSync(ctx->IoTarget, reinterpret_cast<PBRB>(brb), 3000);
    UntrackChannel(ctx, ChannelHandle);
    ctx->BthInterface.BthFreeBrb(reinterpret_cast<PBRB>(brb));
    return status;
}

VOID OpenA2dpCloseAllChannels(_In_ WDFDEVICE Device) {
    auto* ctx = GetDeviceContext(Device);
    for (int i = 0; i < OPENA2DP_MAX_CHANNELS; ++i) {
        WdfSpinLockAcquire(ctx->ChannelLock);
        L2CAP_CHANNEL_HANDLE handle = ctx->OpenChannels[i];
        ctx->OpenChannels[i] = nullptr;
        WdfSpinLockRelease(ctx->ChannelLock);
        if (handle != nullptr) {
            OpenA2dpCloseL2capChannel(Device, handle);
        }
    }
}

NTSTATUS OpenA2dpSendL2cap(
    _In_ WDFDEVICE Device,
    _In_ POPENA2DP_L2CAP_SEND_REQ Request
) {
    auto* ctx = GetDeviceContext(Device);
    if (!ctx->BthInterfaceReady || Request->ChannelHandle == 0 ||
        Request->PayloadLength == 0 || Request->PayloadLength > OPENA2DP_MAX_L2CAP_PAYLOAD) {
        return STATUS_INVALID_PARAMETER;
    }

    auto* brb = reinterpret_cast<struct _BRB_L2CA_ACL_TRANSFER*>(
        ctx->BthInterface.BthAllocateBrb(BRB_L2CA_ACL_TRANSFER, OPENA2DP_POOL_TAG)
    );
    if (!brb) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    brb->BtAddress = ctx->RemoteAddress;
    brb->ChannelHandle = reinterpret_cast<L2CAP_CHANNEL_HANDLE>(Request->ChannelHandle);
    brb->TransferFlags = ACL_TRANSFER_DIRECTION_OUT;
    brb->BufferSize = Request->PayloadLength;
    brb->Buffer = Request->Payload;
    brb->BufferMDL = nullptr;

    NTSTATUS status = SubmitBrbSync(ctx->IoTarget, reinterpret_cast<PBRB>(brb), 2000);
    ctx->BthInterface.BthFreeBrb(reinterpret_cast<PBRB>(brb));
    return status;
}

NTSTATUS OpenA2dpRecvL2cap(
    _In_ WDFDEVICE Device,
    _In_ POPENA2DP_L2CAP_RECV_REQ Request,
    _Out_ POPENA2DP_L2CAP_RECV_RESP Response
) {
    auto* ctx = GetDeviceContext(Device);
    // Copy inputs BEFORE RtlZeroMemory(Response) because METHOD_BUFFERED aliases both!
    unsigned __int64 channelHandle = Request->ChannelHandle;
    ULONG timeoutMs = Request->TimeoutMs > 0 ? Request->TimeoutMs : 2000;

    if (!ctx->BthInterfaceReady || channelHandle == 0) {
        return STATUS_INVALID_PARAMETER;
    }

    auto* brb = reinterpret_cast<struct _BRB_L2CA_ACL_TRANSFER*>(
        ctx->BthInterface.BthAllocateBrb(BRB_L2CA_ACL_TRANSFER, OPENA2DP_POOL_TAG)
    );
    if (!brb) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    RtlZeroMemory(Response, sizeof(*Response));
    brb->BtAddress = ctx->RemoteAddress;
    brb->ChannelHandle = reinterpret_cast<L2CAP_CHANNEL_HANDLE>(channelHandle);
    brb->TransferFlags = ACL_TRANSFER_DIRECTION_IN | ACL_SHORT_TRANSFER_OK;
    brb->BufferSize = OPENA2DP_MAX_L2CAP_PAYLOAD;
    brb->Buffer = Response->Payload;
    brb->BufferMDL = nullptr;

    NTSTATUS status = SubmitBrbSync(ctx->IoTarget, reinterpret_cast<PBRB>(brb), timeoutMs);
    if (NT_SUCCESS(status)) {
        Response->PayloadLength = brb->BufferSize;
    }

    ctx->BthInterface.BthFreeBrb(reinterpret_cast<PBRB>(brb));
    return status;
}
