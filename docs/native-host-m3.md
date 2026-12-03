# MAID Windows x64 原生会话宿主 · M3 正式版

此版本用离线示例任务演示安装、启动、独立升级、回退和卸载后的证据回查。ZIP 自带 Python，不需要登录、联网运行或管理员权限。

在 Assets 下载 **M3-Windows-x64-offline.zip**。完整解压到可写的新目录，用普通 PowerShell 执行 `.\verify.cmd`。预期输出 PASS，退出码为 0；保留生成的 receipt-* 文件夹。

## 下载中断怎么办？

在可写的下载目录打开 PowerShell。若已留下未完成的 ZIP，请确认它来自本次发布、文件名与下方一致。在同一目录重复运行下面的命令，它会从已有字节继续下载：

```powershell
$url = 'https://github.com/cgy0071/MAID/releases/download/native-host-m3/M3-Windows-x64-offline.zip'
$file = 'M3-Windows-x64-offline.zip'
curl.exe -fL -C - -o $file $url
```

若整包反复超时，可改用下列分段方式。沿用上面的两个变量；整包共 11,078,065 字节。每次只取 1 MiB，已经完整下载的分段会跳过。请在同一目录重跑；合并结果另存，不覆盖原有 ZIP。

```powershell
$size = 11078065
$parts = foreach ($start in 0..10) {
    $lo = $start * 1MB
    $hi = [Math]::Min($size - 1, $lo + 1MB - 1)
    $part = "$file.part$start"
    if (!(Test-Path $part) -or (Get-Item $part).Length -ne ($hi-$lo+1)) {
        $code = curl.exe -fsSL --range "$lo-$hi" -o "$part.tmp" -w '%{http_code}' $url
        if ($LASTEXITCODE -ne 0 -or $code -ne '206' -or (Get-Item "$part.tmp").Length -ne ($hi-$lo+1)) { throw "Segment $start incomplete; retry here." }
        Move-Item -Force "$part.tmp" $part
    }
    $part
}
$file = 'M3-Windows-x64-offline.recovered.zip'
$out = [IO.File]::Create($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($file))
try { foreach ($part in $parts) { $bytes = [IO.File]::ReadAllBytes((Resolve-Path $part).Path); $out.Write($bytes,0,$bytes.Length) } } finally { $out.Dispose() }
```

无论采用哪种下载方式，解压前都应核对最终 ZIP。如果校验失败，请不要运行，换一个空目录重新下载。

```powershell
$expected = 'a9e4e758c9e845f0a35b42a2ef9e2170539909409bb65e44ec22a12c57275933'
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash -ne $expected) { throw 'SHA-256 mismatch' }
'SHA-256 OK'
```

## 实测覆盖范围

本地未提权复验通过 12/12 项。第二台 Windows 11 家庭版 x64（内部版本 26300）从 GitHub 下载同一附件，分段合并后摘要一致，运行 PASS、退出码 0，12 项检查通过，覆盖升级、回退及卸载后查回证据。第二台机器的账户属于管理员组，进程未提权；已安装 Herdr 0.9.5，但测试环境中无法发现它。尚未验证“系统从未安装 Herdr，且登录账户不属于管理员组”的组合。此正式版仅指原生宿主 M3 离线体验包。