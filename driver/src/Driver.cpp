// OpenA2DP KMDF 1.15 Bluetooth Profile Driver v0.8
// Multi-Device L2CAP IOCTL Bridge + EvtFileClose Auto-Cleanup (Zero ACX)
#include <initguid.h>
#include "driver_internal.h"

extern "C" DRIVER_INITIALIZE DriverEntry;
EVT_WDF_DRIVER_DEVICE_ADD OpenA2dpEvtDeviceAdd;
EVT_WDF_DEVICE_PREPARE_HARDWARE OpenA2dpEvtDevicePrepareHardware;
EVT_WDF_DEVICE_RELEASE_HARDWARE OpenA2dpEvtDeviceReleaseHardware;
EVT_WDF_FILE_CLOSE OpenA2dpEvtFileClose;
EVT_WDF_IO_QUEUE_IO_DEVICE_CONTROL OpenA2dpEvtIoDeviceControl;

extern "C" NTSTATUS DriverEntry(
    _In_ PDRIVER_OBJECT DriverObject,
    _In_ PUNICODE_STRING RegistryPath
) {
    WDF_DRIVER_CONFIG config;
    WDF_DRIVER_CONFIG_INIT(&config, OpenA2dpEvtDeviceAdd);
    config.DriverPoolTag = OPENA2DP_POOL_TAG;

    return WdfDriverCreate(DriverObject, RegistryPath, WDF_NO_OBJECT_ATTRIBUTES, &config, WDF_NO_HANDLE);
}

VOID OpenA2dpEvtFileClose(_In_ WDFFILEOBJECT FileObject) {
    WDFDEVICE device = WdfFileObjectGetDevice(FileObject);
    if (device != nullptr) {
        // Auto-close L2CAP channels when a2dp-service exits (prevents Win32 error 71)
        OpenA2dpCloseAllChannels(device);
    }
}

NTSTATUS OpenA2dpEvtDeviceAdd(
    _In_ WDFDRIVER Driver,
    _Inout_ PWDFDEVICE_INIT DeviceInit
) {
    UNREFERENCED_PARAMETER(Driver);

    WDF_PNPPOWER_EVENT_CALLBACKS pnpCallbacks;
    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&pnpCallbacks);
    pnpCallbacks.EvtDevicePrepareHardware = OpenA2dpEvtDevicePrepareHardware;
    pnpCallbacks.EvtDeviceReleaseHardware = OpenA2dpEvtDeviceReleaseHardware;
    WdfDeviceInitSetPnpPowerEventCallbacks(DeviceInit, &pnpCallbacks);

    WDF_FILEOBJECT_CONFIG fileConfig;
    WDF_FILEOBJECT_CONFIG_INIT(&fileConfig, WDF_NO_EVENT_CALLBACK, OpenA2dpEvtFileClose, WDF_NO_EVENT_CALLBACK);
    WdfDeviceInitSetFileObjectConfig(DeviceInit, &fileConfig, WDF_NO_OBJECT_ATTRIBUTES);

    WDF_OBJECT_ATTRIBUTES attrs;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attrs, DEVICE_CONTEXT);

    WDFDEVICE device = nullptr;
    NTSTATUS status = WdfDeviceCreate(&DeviceInit, &attrs, &device);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    auto* ctx = GetDeviceContext(device);
    RtlZeroMemory(ctx, sizeof(*ctx));
    ctx->IoTarget = WdfDeviceGetIoTarget(device);

    status = WdfSpinLockCreate(WDF_NO_OBJECT_ATTRIBUTES, &ctx->ChannelLock);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    status = WdfDeviceCreateDeviceInterface(device, &GUID_DEVINTERFACE_OPENA2DP, nullptr);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    WDF_IO_QUEUE_CONFIG queueConfig;
    WDF_IO_QUEUE_CONFIG_INIT_DEFAULT_QUEUE(&queueConfig, WdfIoQueueDispatchParallel);
    queueConfig.EvtIoDeviceControl = OpenA2dpEvtIoDeviceControl;

    return WdfIoQueueCreate(device, &queueConfig, WDF_NO_OBJECT_ATTRIBUTES, WDF_NO_HANDLE);
}

NTSTATUS OpenA2dpEvtDevicePrepareHardware(
    _In_ WDFDEVICE Device,
    _In_ WDFCMRESLIST ResourcesRaw,
    _In_ WDFCMRESLIST ResourcesTranslated
) {
    UNREFERENCED_PARAMETER(ResourcesRaw);
    UNREFERENCED_PARAMETER(ResourcesTranslated);

    auto* ctx = GetDeviceContext(Device);
    NTSTATUS status = WdfFdoQueryForInterface(
        Device,
        &GUID_BTHDDI_PROFILE_DRIVER_INTERFACE,
        reinterpret_cast<PINTERFACE>(&ctx->BthInterface),
        sizeof(ctx->BthInterface),
        BTHDDI_PROFILE_DRIVER_INTERFACE_VERSION_FOR_QI,
        nullptr
    );
    if (!NT_SUCCESS(status)) {
        return status;
    }
    ctx->BthInterfaceReady = TRUE;
    OpenA2dpQueryRemoteDeviceInfo(Device);
    return STATUS_SUCCESS;
}

NTSTATUS OpenA2dpEvtDeviceReleaseHardware(
    _In_ WDFDEVICE Device,
    _In_ WDFCMRESLIST ResourcesTranslated
) {
    UNREFERENCED_PARAMETER(ResourcesTranslated);
    OpenA2dpCloseAllChannels(Device);
    return STATUS_SUCCESS;
}

VOID OpenA2dpEvtIoDeviceControl(
    _In_ WDFQUEUE Queue,
    _In_ WDFREQUEST Request,
    _In_ size_t OutputBufferLength,
    _In_ size_t InputBufferLength,
    _In_ ULONG IoControlCode
) {
    WDFDEVICE device = WdfIoQueueGetDevice(Queue);
    auto* ctx = GetDeviceContext(device);
    NTSTATUS status = STATUS_INVALID_DEVICE_REQUEST;
    size_t bytesReturned = 0;

    switch (IoControlCode) {
    case IOCTL_OPENA2DP_GET_DEVICE_INFO: {
        POPENA2DP_DEVICE_INFO_RESP resp = nullptr;
        if (OutputBufferLength < sizeof(*resp)) {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }
        status = WdfRequestRetrieveOutputBuffer(Request, sizeof(*resp), reinterpret_cast<PVOID*>(&resp), nullptr);
        if (NT_SUCCESS(status)) {
            RtlZeroMemory(resp, sizeof(*resp));
            resp->BtAddress = ctx->RemoteAddress;
            RtlCopyMemory(resp->Name, ctx->RemoteName, sizeof(resp->Name) - 1);
            bytesReturned = sizeof(*resp);
        }
        break;
    }

    case IOCTL_OPENA2DP_OPEN_L2CAP: {
        POPENA2DP_L2CAP_OPEN_REQ req = nullptr;
        POPENA2DP_L2CAP_OPEN_RESP resp = nullptr;
        if (InputBufferLength < sizeof(*req) || OutputBufferLength < sizeof(*resp)) {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }
        status = WdfRequestRetrieveInputBuffer(Request, sizeof(*req), reinterpret_cast<PVOID*>(&req), nullptr);
        if (NT_SUCCESS(status)) {
            status = WdfRequestRetrieveOutputBuffer(Request, sizeof(*resp), reinterpret_cast<PVOID*>(&resp), nullptr);
        }
        if (NT_SUCCESS(status)) {
            OpenA2dpOpenL2capChannel(device, req, resp);
            bytesReturned = sizeof(*resp);
            status = STATUS_SUCCESS;
        }
        break;
    }

    case IOCTL_OPENA2DP_CLOSE_L2CAP: {
        POPENA2DP_L2CAP_CLOSE_REQ req = nullptr;
        if (InputBufferLength < sizeof(*req)) {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }
        status = WdfRequestRetrieveInputBuffer(Request, sizeof(*req), reinterpret_cast<PVOID*>(&req), nullptr);
        if (NT_SUCCESS(status)) {
            status = OpenA2dpCloseL2capChannel(device, reinterpret_cast<L2CAP_CHANNEL_HANDLE>(req->ChannelHandle));
        }
        break;
    }

    case IOCTL_OPENA2DP_SEND_L2CAP: {
        POPENA2DP_L2CAP_SEND_REQ req = nullptr;
        if (InputBufferLength < sizeof(*req)) {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }
        status = WdfRequestRetrieveInputBuffer(Request, sizeof(*req), reinterpret_cast<PVOID*>(&req), nullptr);
        if (NT_SUCCESS(status)) {
            status = OpenA2dpSendL2cap(device, req);
        }
        break;
    }

    case IOCTL_OPENA2DP_RECV_L2CAP: {
        POPENA2DP_L2CAP_RECV_REQ req = nullptr;
        POPENA2DP_L2CAP_RECV_RESP resp = nullptr;
        if (InputBufferLength < sizeof(*req) || OutputBufferLength < sizeof(*resp)) {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }
        status = WdfRequestRetrieveInputBuffer(Request, sizeof(*req), reinterpret_cast<PVOID*>(&req), nullptr);
        if (NT_SUCCESS(status)) {
            status = WdfRequestRetrieveOutputBuffer(Request, sizeof(*resp), reinterpret_cast<PVOID*>(&resp), nullptr);
        }
        if (NT_SUCCESS(status)) {
            status = OpenA2dpRecvL2cap(device, req, resp);
            if (NT_SUCCESS(status)) {
                bytesReturned = sizeof(*resp);
            }
        }
        break;
    }

    default:
        break;
    }

    WdfRequestCompleteWithInformation(Request, status, bytesReturned);
}
