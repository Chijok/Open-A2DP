#pragma once

#ifdef _KERNEL_MODE
#include <ntddk.h>
#else
#include <winioctl.h>
#include <stdint.h>
#endif

// {7B8A2D01-4E5F-49A1-9C3B-1D8E2F4A6B01}
DEFINE_GUID(GUID_DEVINTERFACE_OPENA2DP,
    0x7b8a2d01, 0x4e5f, 0x49a1, 0x9c, 0x3b, 0x1d, 0x8e, 0x2f, 0x4a, 0x6b, 0x01);

#define FILE_DEVICE_OPENA2DP   0x8A2D

#define IOCTL_OPENA2DP_GET_DEVICE_INFO CTL_CODE(FILE_DEVICE_OPENA2DP, 0x800, METHOD_BUFFERED, FILE_READ_ACCESS)
#define IOCTL_OPENA2DP_OPEN_L2CAP      CTL_CODE(FILE_DEVICE_OPENA2DP, 0x801, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_OPENA2DP_CLOSE_L2CAP     CTL_CODE(FILE_DEVICE_OPENA2DP, 0x802, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_OPENA2DP_SEND_L2CAP      CTL_CODE(FILE_DEVICE_OPENA2DP, 0x803, METHOD_BUFFERED, FILE_WRITE_ACCESS)
#define IOCTL_OPENA2DP_RECV_L2CAP      CTL_CODE(FILE_DEVICE_OPENA2DP, 0x804, METHOD_BUFFERED, FILE_READ_ACCESS)
#define IOCTL_OPENA2DP_READ_PCM        CTL_CODE(FILE_DEVICE_OPENA2DP, 0x805, METHOD_BUFFERED, FILE_READ_ACCESS)

#define OPENA2DP_MAX_L2CAP_PAYLOAD 1024
// Up to 20 ms of 48 kHz 16-bit stereo PCM (480 frames * 4 B * 2 = 3840 B)
#define OPENA2DP_MAX_PCM_CHUNK     3840

#pragma pack(push, 1)

typedef struct _OPENA2DP_DEVICE_INFO_RESP {
    unsigned __int64 BtAddress;
    char             Name[248];
} OPENA2DP_DEVICE_INFO_RESP, *POPENA2DP_DEVICE_INFO_RESP;

typedef struct _OPENA2DP_L2CAP_OPEN_REQ {
    unsigned __int64 BtAddress;
    unsigned short   Psm;
    unsigned short   OutMtu;
} OPENA2DP_L2CAP_OPEN_REQ, *POPENA2DP_L2CAP_OPEN_REQ;

typedef struct _OPENA2DP_L2CAP_OPEN_RESP {
    unsigned __int64 ChannelHandle;
    unsigned short   NegotiatedOutMtu;
    unsigned short   NegotiatedInMtu;
    unsigned short   L2capResponse;
    unsigned short   L2capResponseStatus;
    int              NtStatus;
} OPENA2DP_L2CAP_OPEN_RESP, *POPENA2DP_L2CAP_OPEN_RESP;

typedef struct _OPENA2DP_L2CAP_CLOSE_REQ {
    unsigned __int64 ChannelHandle;
} OPENA2DP_L2CAP_CLOSE_REQ, *POPENA2DP_L2CAP_CLOSE_REQ;

typedef struct _OPENA2DP_L2CAP_SEND_REQ {
    unsigned __int64 ChannelHandle;
    unsigned int     PayloadLength;
    unsigned char    Payload[OPENA2DP_MAX_L2CAP_PAYLOAD];
} OPENA2DP_L2CAP_SEND_REQ, *POPENA2DP_L2CAP_SEND_REQ;

typedef struct _OPENA2DP_L2CAP_RECV_REQ {
    unsigned __int64 ChannelHandle;
    unsigned int     TimeoutMs;
} OPENA2DP_L2CAP_RECV_REQ, *POPENA2DP_L2CAP_RECV_REQ;

typedef struct _OPENA2DP_L2CAP_RECV_RESP {
    unsigned int     PayloadLength;
    unsigned char    Payload[OPENA2DP_MAX_L2CAP_PAYLOAD];
} OPENA2DP_L2CAP_RECV_RESP, *POPENA2DP_L2CAP_RECV_RESP;

typedef struct _OPENA2DP_PCM_READ_REQ {
    unsigned int     MaxBytes;
    unsigned int     TimeoutMs;
} OPENA2DP_PCM_READ_REQ, *POPENA2DP_PCM_READ_REQ;

typedef struct _OPENA2DP_PCM_READ_RESP {
    unsigned int     BytesRead;
    unsigned int     StreamRunning;
    unsigned char    Data[OPENA2DP_MAX_PCM_CHUNK];
} OPENA2DP_PCM_READ_RESP, *POPENA2DP_PCM_READ_RESP;

#pragma pack(pop)
