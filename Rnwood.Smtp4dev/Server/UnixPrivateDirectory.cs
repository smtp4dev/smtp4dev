using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

namespace Rnwood.Smtp4dev.Server
{
    /// <summary>
    /// Creates folders which only the current user can change, on Linux and macOS.
    /// </summary>
    [UnsupportedOSPlatform("windows")]
    internal static class UnixPrivateDirectory
    {
        private const UnixFileMode Private = UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute;
        private const UnixFileMode Sticky = UnixFileMode.StickyBit;

        /// <summary>
        /// Creates the folder if necessary and makes it private. Throws if another user could already change
        /// it, or any folder above it.
        /// </summary>
        public static void Create(string directory)
        {
            Directory.CreateDirectory(directory, Private);

            uint uid = Function<GetId>("geteuid")();
            uint gid = Function<GetId>("getegid")();
            int depth = 0;
            for (string folder = Canonical(directory); folder != null; folder = Path.GetDirectoryName(folder), depth++)
            {
                (uint owner, uint group) = GetOwner(folder);
                UnixFileMode mode = File.GetUnixFileMode(folder);

                // The folder itself must be ours; those above it may also be root's
                bool owned = owner == uid || (depth > 0 && owner == 0);

                // Above it, a sticky folder such as /tmp is safe, as is a group which is root's or the
                // user's private one
                bool writable;
                if (depth == 0)
                {
                    writable = (mode & (UnixFileMode.GroupWrite | UnixFileMode.OtherWrite)) != 0;
                }
                else
                {
                    bool trustedGroup = group == 0 || (group == gid && gid == uid);
                    writable = (mode & Sticky) == 0
                        && ((mode & UnixFileMode.OtherWrite) != 0 || ((mode & UnixFileMode.GroupWrite) != 0 && !trustedGroup));
                }

                if (!owned || writable)
                {
                    throw new UnauthorizedAccessException($"other users could change {folder}");
                }
            }

            // Whatever is created inside, with whatever permissions, others cannot reach it
            File.SetUnixFileMode(directory, Private);
        }

        private static string Canonical(string path)
        {
            IntPtr result = Function<RealPath>("realpath")(path, IntPtr.Zero);
            if (result == IntPtr.Zero)
            {
                throw new IOException($"cannot resolve {path}");
            }

            try
            {
                return Marshal.PtrToStringUTF8(result);
            }
            finally
            {
                Function<Free>("free")(result);
            }
        }

        // .NET does not say who owns a file
        private static (uint Owner, uint Group) GetOwner(string path)
        {
            IntPtr buffer = Marshal.AllocHGlobal(512);
            try
            {
                int result;
                int ownerOffset;
                if (OperatingSystem.IsMacOS())
                {
                    string name = RuntimeInformation.ProcessArchitecture == Architecture.X64 ? "stat$INODE64" : "stat";
                    result = Function<Stat>(name)(path, buffer);
                    ownerOffset = 16;
                }
                else
                {
                    // Unlike stat, the layout of what statx returns is the same on every processor
                    const int currentDirectory = -100;
                    const uint basicStats = 0x7ff;
                    result = Function<Statx>("statx")(currentDirectory, path, 0, basicStats, buffer);
                    ownerOffset = 20;
                }

                if (result != 0)
                {
                    throw new IOException($"cannot read the owner of {path}");
                }

                return ((uint)Marshal.ReadInt32(buffer, ownerOffset), (uint)Marshal.ReadInt32(buffer, ownerOffset + 4));
            }
            finally
            {
                Marshal.FreeHGlobal(buffer);
            }
        }

        private static T Function<T>(string name) where T : Delegate
        {
            if (!NativeLibrary.TryGetExport(NativeLibrary.GetMainProgramHandle(), name, out IntPtr address))
            {
                throw new PlatformNotSupportedException($"cannot check the permissions: {name} is not available");
            }

            return Marshal.GetDelegateForFunctionPointer<T>(address);
        }

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate uint GetId();

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate IntPtr RealPath([MarshalAs(UnmanagedType.LPUTF8Str)] string path, IntPtr resolved);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate void Free(IntPtr pointer);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int Stat([MarshalAs(UnmanagedType.LPUTF8Str)] string path, IntPtr buffer);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int Statx(int directory, [MarshalAs(UnmanagedType.LPUTF8Str)] string path, int flags,
            uint mask, IntPtr buffer);
    }
}
