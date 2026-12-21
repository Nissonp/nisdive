' NisDive launcher: makes sure the local speech-to-text servers, neural voice, and Ollama are
' running (hidden), then starts NisDive with no console window.
Option Explicit
Dim sh, fso, root, whisper, pyw, ollama
Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
root = sh.ExpandEnvironmentStrings("%USERPROFILE%") & "\NisDive"
whisper = root & "\whisper"

' whisper.cpp server on 127.0.0.1:8081
If Not PortOpen(8081) Then
  If fso.FileExists(whisper & "\whisper-server.exe") Then
    sh.CurrentDirectory = whisper
    sh.Run """" & whisper & "\whisper-server.exe"" -m """ & whisper & "\ggml-base.en.bin"" --host 127.0.0.1 --port 8081 -t 8", 0, False
  End If
End If

' NisDive bridge on 127.0.0.1:8080 (turns NisDive's raw WAV upload into what whisper-server expects)
If Not PortOpen(8080) Then
  pyw = FindPythonw()
  If fso.FileExists(whisper & "\whisper-bridge.py") Then
    sh.Run """" & pyw & """ """ & whisper & "\whisper-bridge.py""", 0, False
  End If
End If

' Local neural voice on 127.0.0.1:8082. Kokoro (af_heart) when its venv and model
' are installed under tts\kokoro; the Kokoro server itself falls back to Piper if
' the model cannot load. Piper alone when Kokoro is not installed.
If Not PortOpen(8082) Then
  Dim kokoroPyw
  kokoroPyw = root & "\tts\kokoro\venv\Scripts\pythonw.exe"
  If fso.FileExists(kokoroPyw) And fso.FileExists(root & "\tts\kokoro\kokoro-v1.0.onnx") And fso.FileExists(root & "\tts\kokoro-tts-server.py") Then
    sh.CurrentDirectory = root & "\tts"
    sh.Run """" & kokoroPyw & """ """ & root & "\tts\kokoro-tts-server.py""", 0, False
  ElseIf fso.FileExists(root & "\tts\piper-tts-server.py") Then
    pyw = FindPythonw()
    sh.CurrentDirectory = root & "\tts"
    sh.Run """" & pyw & """ """ & root & "\tts\piper-tts-server.py""", 0, False
  End If
End If

' Ollama on 127.0.0.1:11434
If Not PortOpen(11434) Then
  ollama = sh.ExpandEnvironmentStrings("%LOCALAPPDATA%") & "\Programs\Ollama\ollama.exe"
  If fso.FileExists(ollama) Then sh.Run """" & ollama & """ serve", 0, False
End If

' Give the speech bridge a moment if it was just started.
Dim i
For i = 1 To 20
  If PortOpen(8080) Then Exit For
  WScript.Sleep 250
Next

' Load the local model and keep it in memory for 24 hours, so planning does not
' start with a cold model load. Sent asynchronously; errors are ignored.
If PortOpen(11434) Then
  On Error Resume Next
  Dim warmHttp
  Set warmHttp = CreateObject("MSXML2.ServerXMLHTTP.6.0")
  warmHttp.setTimeouts 1000, 1000, 1000, 1000
  warmHttp.open "POST", "http://127.0.0.1:11434/api/generate", True
  warmHttp.setRequestHeader "Content-Type", "application/json"
  warmHttp.send "{""model"":""llama3.2:3b"",""keep_alive"":""24h""}"
  On Error GoTo 0
End If

sh.CurrentDirectory = root & "\dist\nisdive"
sh.Run """" & root & "\dist\nisdive\nisdive.exe""", 1, False

Function FindPythonw()
  Dim base, d
  ' Prefer a real interpreter folder (pythoncore-*) over the small launcher in Python\bin.
  base = sh.ExpandEnvironmentStrings("%LOCALAPPDATA%") & "\Python"
  If fso.FolderExists(base) Then
    For Each d In fso.GetFolder(base).SubFolders
      If LCase(Left(d.Name, 10)) = "pythoncore" And fso.FileExists(d.Path & "\pythonw.exe") Then
        FindPythonw = d.Path & "\pythonw.exe"
        Exit Function
      End If
    Next
  End If
  base = sh.ExpandEnvironmentStrings("%LOCALAPPDATA%") & "\Programs\Python"
  If fso.FolderExists(base) Then
    For Each d In fso.GetFolder(base).SubFolders
      If fso.FileExists(d.Path & "\pythonw.exe") Then
        FindPythonw = d.Path & "\pythonw.exe"
        Exit Function
      End If
    Next
  End If
  FindPythonw = "pythonw.exe"
End Function

Function PortOpen(port)
  Dim http
  PortOpen = False
  On Error Resume Next
  Set http = CreateObject("MSXML2.ServerXMLHTTP.6.0")
  http.setTimeouts 500, 500, 800, 800
  http.open "GET", "http://127.0.0.1:" & port & "/", False
  http.send
  If Err.Number = 0 Then PortOpen = True
  On Error GoTo 0
End Function
