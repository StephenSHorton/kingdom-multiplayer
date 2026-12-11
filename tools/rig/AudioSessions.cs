// Read-mostly view of Windows audio sessions for one process (Core Audio COM, no dependencies).
// Used by run-game.ps1 to prove the game makes no sound, and to mute its session in an emergency.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace KmpRig
{
    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    class MMDeviceEnumeratorCo { }

    [Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceEnumerator
    {
        [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device);
    }

    [Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceCollection
    {
        [PreserveSig] int GetCount(out int count);
        [PreserveSig] int Item(int index, out IMMDevice device);
    }

    [Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDevice
    {
        [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
    }

    [Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionManager2
    {
        [PreserveSig] int GetAudioSessionControl(IntPtr guid, int flags, out IntPtr ctl);
        [PreserveSig] int GetSimpleAudioVolume(IntPtr guid, int flags, out IntPtr vol);
        [PreserveSig] int GetSessionEnumerator(out IAudioSessionEnumerator e);
    }

    [Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionEnumerator
    {
        [PreserveSig] int GetCount(out int count);
        [PreserveSig] int GetSession(int index, out IAudioSessionControl2 session);
    }

    [Guid("bfb7ff88-7239-4fc9-8fa2-07c950be9c6d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionControl2
    {
        [PreserveSig] int GetState(out int state);
        [PreserveSig] int GetDisplayName(out IntPtr name);
        [PreserveSig] int SetDisplayName(IntPtr name, IntPtr ctx);
        [PreserveSig] int GetIconPath(out IntPtr path);
        [PreserveSig] int SetIconPath(IntPtr path, IntPtr ctx);
        [PreserveSig] int GetGroupingParam(out Guid g);
        [PreserveSig] int SetGroupingParam(IntPtr g, IntPtr ctx);
        [PreserveSig] int RegisterAudioSessionNotification(IntPtr n);
        [PreserveSig] int UnregisterAudioSessionNotification(IntPtr n);
        [PreserveSig] int GetSessionIdentifier(out IntPtr id);
        [PreserveSig] int GetSessionInstanceIdentifier(out IntPtr id);
        [PreserveSig] int GetProcessId(out uint pid);
    }

    [Guid("C02216F6-8C67-4B5B-9D00-D008E73E0064"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioMeterInformation
    {
        [PreserveSig] int GetPeakValue(out float peak);
    }

    [Guid("87CE5498-68D6-44E5-9215-6DA47EF883D8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface ISimpleAudioVolume
    {
        [PreserveSig] int SetMasterVolume(float level, ref Guid ctx);
        [PreserveSig] int GetMasterVolume(out float level);
        [PreserveSig] int SetMute(bool mute, ref Guid ctx);
        [PreserveSig] int GetMute(out bool mute);
    }

    public class SessionInfo
    {
        public uint Pid;
        public int State;
        public float Peak;
        public bool Muted;
        public float Volume;
    }

    public static class Audio
    {
        static List<IAudioSessionControl2> Sessions(uint pid)
        {
            var result = new List<IAudioSessionControl2>();
            var en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCo();
            IMMDeviceCollection devs;
            if (en.EnumAudioEndpoints(0 /*eRender*/, 1 /*ACTIVE*/, out devs) != 0) return result;
            int n; devs.GetCount(out n);
            Guid iid = typeof(IAudioSessionManager2).GUID;
            for (int i = 0; i < n; i++)
            {
                IMMDevice dev;
                if (devs.Item(i, out dev) != 0) continue;
                object o;
                if (dev.Activate(ref iid, 23 /*CLSCTX_ALL*/, IntPtr.Zero, out o) != 0) continue;
                var mgr = (IAudioSessionManager2)o;
                IAudioSessionEnumerator se;
                if (mgr.GetSessionEnumerator(out se) != 0) continue;
                int c; se.GetCount(out c);
                for (int j = 0; j < c; j++)
                {
                    IAudioSessionControl2 s;
                    if (se.GetSession(j, out s) != 0) continue;
                    uint p;
                    if (s.GetProcessId(out p) == 0 && p == pid) result.Add(s);
                }
            }
            return result;
        }

        public static SessionInfo[] Query(uint pid)
        {
            var list = new List<SessionInfo>();
            foreach (var s in Sessions(pid))
            {
                var info = new SessionInfo();
                info.Pid = pid;
                s.GetState(out info.State);
                var meter = s as IAudioMeterInformation;
                if (meter != null) meter.GetPeakValue(out info.Peak);
                var vol = s as ISimpleAudioVolume;
                if (vol != null) { vol.GetMute(out info.Muted); vol.GetMasterVolume(out info.Volume); }
                list.Add(info);
            }
            return list.ToArray();
        }

        public static int SetMute(uint pid, bool mute)
        {
            int n = 0;
            Guid ctx = Guid.Empty;
            foreach (var s in Sessions(pid))
            {
                var vol = s as ISimpleAudioVolume;
                if (vol != null && vol.SetMute(mute, ref ctx) == 0) n++;
            }
            return n;
        }
    }
}
