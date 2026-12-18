#pragma once

#include <ntddk.h>
#include <wdf.h>
#include <bthdef.h>
#include <bthddi.h>
#include <bthioctl.h>
#include <bthguid.h>
#include "open_a2dp_ioctl.h"

#define OPENA2DP_POOL_TAG       'A2DP'
#define OPENA2DP_MAX_CHANNELS   4

typedef struct _DEVICE_CONTEXT {
    WDFIOTARGET                  IoTarget;
    BTH_PROFILE_DRIVER_INTERFACE BthInterface;
    BOOLEAN                      BthInterfaceReady;
    BTH_ADDR                     RemoteAddress;
    CHAR                         RemoteName[248];
    L2CAP_CHANNEL_HANDLE         OpenChannels[OPENA2DP_MAX_CHANNELS];
    WDFSPINLOCK                  ChannelLock;
} DEVICE_CONTEXT, *PDEVICE_CONTEXT;

WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(DEVICE_CONTEXT, GetDeviceContext)

NTSTATUS OpenA2dpQueryRemoteDeviceInfo(_In_ WDFDEVICE Device);
NTSTATUS OpenA2dpOpenL2capChannel(
    _In_ WDFDEVICE Device,
    _In_ POPENA2DP_L2CAP_OPEN_REQ Request,
    _Out_ POPENA2DP_L2CAP_OPEN_RESP Response
);
NTSTATUS OpenA2dpCloseL2capChannel(
    _In_ WDFDEVICE Device,
    _In_ L2CAP_CHANNEL_HANDLE ChannelHandle
);
VOID OpenA2dpCloseAllChannels(_In_ WDFDEVICE Device);
NTSTATUS OpenA2dpSendL2cap(
    _In_ WDFDEVICE Device,
    _In_ POPENA2DP_L2CAP_SEND_REQ Request
);
NTSTATUS OpenA2dpRecvL2cap(
    _In_ WDFDEVICE Device,
    _In_ POPENA2DP_L2CAP_RECV_REQ Request,
    _Out_ POPENA2DP_L2CAP_RECV_RESP Response
);
