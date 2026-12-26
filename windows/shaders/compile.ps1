# GPUI's build script compiles its shaders only on Windows, with a program of the SDK. These
# are the same, for everybody else. Any Windows can make them again, because their compiler
# is a part of it:
#
#   compile.ps1 FOLDER_OF_GPUI\src\platform\windows OUTPUT_FOLDER
param([string]$Source, [string]$Output)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
[ComImport, Guid("8BA5FB08-" + "5195-40e2-AC58-0D989C3A0102"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface Blob {
    [PreserveSig] IntPtr GetBufferPointer();
    [PreserveSig] UIntPtr GetBufferSize();
}
public static class Shaders {
    [DllImport("d3dcompiler_47.dll")]
    static extern int D3DCompileFromFile([MarshalAs(UnmanagedType.LPWStr)] string file, IntPtr defines, IntPtr include,
        [MarshalAs(UnmanagedType.LPStr)] string entry, [MarshalAs(UnmanagedType.LPStr)] string target, uint flags, uint effect,
        out Blob code, out Blob errors);
    static byte[] Bytes(Blob blob) {
        var bytes = new byte[(int)blob.GetBufferSize()];
        Marshal.Copy(blob.GetBufferPointer(), bytes, 0, bytes.Length);
        return bytes;
    }
    public static byte[] Compile(string file, string entry, string target) {
        Blob code, errors;
        // It finds included files itself, and optimizes as much as it can.
        int result = D3DCompileFromFile(file, IntPtr.Zero, (IntPtr)1, entry, target, 1 << 15, 0, out code, out errors);
        if (result < 0) throw new Exception(entry + ": " + (errors == null ? result.ToString("x") : System.Text.Encoding.ASCII.GetString(Bytes(errors))));
        return Bytes(code);
    }
}
'@
foreach ($module in 'quad', 'shadow', 'path_rasterization', 'path_sprite', 'underline', 'monochrome_sprite', 'polychrome_sprite', 'emoji_rasterization') {
    $file = if ($module -eq 'emoji_rasterization') { 'color_text_raster' } else { 'shaders' }
    foreach ($kind in 'vertex', 'fragment') {
        $target = if ($kind -eq 'vertex') { 'vs_4_1' } else { 'ps_4_1' }
        $shader = [Shaders]::Compile("$Source\$file.hlsl", "${module}_$kind", $target)
        [IO.File]::WriteAllBytes("$Output\${module}_$kind.dxbc", $shader)
    }
}
