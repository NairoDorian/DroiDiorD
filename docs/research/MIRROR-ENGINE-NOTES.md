# Mirror engine research notes (scrcpy protocol, H.264 decode, GPUI paint, input)

Date: 2026-12-21. Read-only survey. Paths are relative to `SRCPY_GUI_OMEGA/repos/` unless they are absolute.
`R:` = `C:\Users\Z\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\`.

**Warning: repo version.** `repos/scrcpy` HEAD is now tag **v5.1**: `meson.build:2` says `version: '5.1'`, and
`server/build.gradle:12-13` says `versionName "5.1"`. For that reason, every scrcpy citation marked `@5.0.1` was
read with `git show v5.0.1:<path>`.

The v5.0.1 to v5.1 diff touches no wire protocol. It changes these things:
- adds server option `vd_name=<str>` (default "scrcpy").
- the client packet merger now prepends the last CONFIG to every key frame, not only to the next packet.
- the client caps packet length at 64 MiB.
- the server gets a 10 s send timeout on its video/audio sockets.
- `binary.h` changes a clamp edge, with the same results.

`control_msg.{c,h}`, `ControlMessage*.java` and `Controller.java` are identical in both tags.

## 1. openh264 (Rust crate)

### Versions
| project | Cargo.toml | Cargo.lock |
|---|---|---|
| Sentinel | `crates/sentinel-core/Cargo.toml:13` `openh264 = "0.9"` | 0.9.9 / sys2 0.9.9 (`Sentinel/Cargo.lock:3695,3705`) |
| handset | `app/Cargo.toml:18` `"0.9.9"` | **0.9.10** / sys2 0.9.9 (`app/Cargo.lock:2833,2843`) |
| DroidMux | `Cargo.toml:61` `"0.9.7"`, behind default feature `decoder-openh264` (`crates/droidmux-control/Cargo.toml:14-15,28`) | 0.9.7 |
| rarebox_next | indirect, through `fadb-scrcpy = "0.8.12"` (`Cargo.toml:34`) | 0.9.9; sys2 patched to `vendor/openh264-sys2` only for the ohos target (`Cargo.toml:92-93`) |

All of them use default features. The registry has no openh264 sources; the facts below come from the
checkout `openh264-rs` (0.9.10).

### Features and build
- `openh264`: `default=["source"]`, `source=["openh264-sys2/source"]`, `libloading=["openh264-sys2/libloading"]` (`openh264-rs/openh264/Cargo.toml:24-27`).
- `openh264-sys2`: `source=["dep:cc","dep:walkdir","dep:nasm-rs"]`, `libloading=["dep:libloading","dep:sha2"]` (`openh264-sys2/Cargo.toml:19-31`).
- `source` compiles the bundled Cisco C++ with `cc::Build...cpp(true)`, so **MSVC cl.exe is required** (`openh264-sys2/build.rs:257-272`).
- **NASM is optional.** It is used for x86/x86_64 only (`build.rs:151-154`), with `-DWIN64` on MSVC x64 (`:183`).
  - If nasm is missing, the build prints "Failed to compile NASM files, not using any assembly." and continues with pure C++ (`:237-243`).
  - Set `OPENH264_NO_ASM` to force pure C++ (`:217-220`).
  - nasm decodes about 2x faster; the README claims "up to 3x" (`openh264/README.md:129`).
- Upstream source is pinned at Cisco commit `1bca62311e447fd9c39fc93de2c4b96cd5ce971c` (`openh264-sys2/upstream/VERSION`).
- `OpenH264API::from_source()` uses the statically linked bundled source (`openh264-sys2/src/lib.rs:123-127`).
- `OpenH264API::from_blob_path(path) -> Result<Self, Error>` loads a Cisco DLL through libloading. The DLL is SHA-256 checked for 2.6.0/2.7.0 (`:160-175`). `unsafe from_blob_path_unchecked` skips the check (`:142-146`).

### API (`openh264-rs/openh264/src/decoder.rs`)
- `Decoder::new() -> Result<Self, Error>` is `from_source()` plus `DecoderConfig::new()` (`:282-285`).
- `Decoder::with_api_config(api: OpenH264API, config: DecoderConfig) -> Result<Self, Error>` (`:292-306`).
- `decode(&mut self, packet: &[u8]) -> Result<Option<DecodedYUV<'_>>, Error>` (`:315`). It uses `decode_frame_no_delay`; `Ok(None)` means no picture yet.
- `decode_with_options(&mut self, &[u8], DecodeOptions)` (`:340`).
- `DecoderConfig::new()` is a const fn. Its defaults are **`Flush::Flush`**, threads 0 and error concealment 0 (`:195-213`).
  - Builder methods: `.flush_after_decode(Flush)` (`:237`), `.debug(bool)` (`:231`), `unsafe .num_threads(u32)` (doc says "will probably segfault", `:225`).
  - `enum Flush { Auto, Flush, NoFlush }` (`:151-159`).
- `DecodedYUV` (I420):
  - `write_rgba8(&self, &mut [u8])` asserts `len == w*h*4`. It uses SIMD when `w%8==0 && h>=2` (`:585-609`).
  - `write_rgb8(&self, &mut [u8])` asserts `len == w*h*3` (`:552-561`).
  - **No BGRA writer exists.**
  - The `YUVSource` trait gives `dimensions() -> (usize, usize)`, `strides() -> (usize, usize, usize)`, and `y()`/`u()`/`v()` (`src/formats/yuv.rs:6+`).
- `nal_units()` is exported, but no surveyed project uses it.

### How projects feed packets
Every project gets annex-B data from MediaCodec as-is (start codes are already present).
- **Sentinel** (`sentinel-core/src/mirror.rs`):
  - It does not use scrcpy-server; it uses its own Kotlin agent with the same 12-byte header and the same flag bits.
  - It calls `Decoder::new()` (`:344`) and recreates the decoder on a SESSION packet (`:364-379`).
  - It stores CONFIG and prepends it to the next packet with `config_packet.extend_from_slice(&packet)` (`:381-395`).
  - On `Ok(Some(yuv))`, it calls `yuv.dimensions()`, allocates `vec![0; w*h*4]`, calls `write_rgba8`, then swaps R and B with `px.swap(0, 2)` (`:397-406`).
  - It treats `Ok(None) | Err(_)` the same: the frame is skipped, with comment "next keyframe recovers" (`:415-417`).
- **handset** (`app/src/stream.rs`) is the best error model:
  - `Decoder::with_api_config(OpenH264API::from_source(), DecoderConfig::new().flush_after_decode(Flush::NoFlush))` (`:79-82`). Comment: a per-call flush "leaks a picture per frame on some streams ... exhausts its pool" (`:77-78`).
  - It feeds CONFIG **alone** and also keeps it (`:105-109`).
  - On `Err` it rebuilds the decoder, replays the saved config, sets `need_key`, and drops non-key frames until a key frame arrives. It gives up after `MAX_RESETS = 3` (`:54,95-121,157-176`).
  - It keeps YUV planes and converts on the GPU.
- **DroidMux** (`droidmux-control/src/decoder.rs`):
  - It calls `Decoder::new()` (`:132`).
  - For BGRA it calls `write_rgba8` and then `swap(0, 2)` (`:192-224`).
  - It feeds CONFIG alone (`pipeline.rs:391-400`).
  - Any decode error ends the session (`:393-399`).
- **rarebox_next** (`crates/rarebox-core/src/scrcpy.rs`):
  - It uses `fadb_scrcpy::decoder::VideoDecoder` (`:337`) and passes the whole payload in (`:374`).
  - It converts `rgba` to BGRA with `swap(0, 2)` (`:375-379`).
  - An `Err` ends the loop (`:389-393`).

### Threading
Every project runs a dedicated std decode thread and keeps only the latest frame:
- Sentinel: `Mutex<Option<Frame>>` (`mirror.rs:82,146,432`).
- DroidMux: `tokio::sync::watch` with `send_replace`, fed by an `mpsc(2)` packet queue (`pipeline.rs:27,68-80,496`).
- handset: `Arc<Mutex<Slot>>` with a `fresh` flag (`stream.rs:137-154`).

### Performance and High profile
- **Speed:** openh264-rs README measures, single thread on a Ryzen 9 7950X3D:
  - 1080p decode: **5.70 ms**, or **2.80 ms with nasm**.
  - YUV to RGB at 1080p: 1.36 ms.
  - Source: `openh264/README.md:71-93`.
- **Profile support:** upstream README claims only "Constrained Baseline ... up to Level 5.2" (`upstream/README.md:25-35`). But:
  - the parser accepts `PRO_MAIN`/`PRO_HIGH` (`codec/decoder/core/src/au_parser.cpp:943-945`);
  - CABAC decode sources exist (`cabac_decoder.cpp`, `parse_mb_syn_cabac.cpp`);
  - only interlaced streams are rejected (`au_parser.cpp:1123`).
- **In practice:** handset decodes a real scrcpy **High 4.1** stream (SPS profile 100) with openh264 (`app/docs/adr/0018-...md:12-17`, `stream.rs:191-194`).
- **No surveyed project passes `profile=`/`level=`.** `another` passes `video_codec_options=max-bframes=0` (+ `latency=1,priority=0,operating-rate:float=<fps>`) (`another/crates/another-core/src/scrcpy.rs:124-151`). quest-scrcpy passes `video_codec_options=latency=0,priority=0` (`quest-scrcpy/src/adb.rs:264`).
- **Fallback:** if a device emits a stream openh264 rejects, send `video_codec_options=profile:int=1` (`AVCProfileBaseline=1`; key format `key[:type]=value`, comma-separated). This was not verified in server source here.

## 2. Media Foundation H.264 (quest-scrcpy, windows 0.62.2)

Required `windows` features: `Win32_Foundation`, `Win32_System_Com`, `Win32_Media_MediaFoundation` (`quest-scrcpy/Cargo.toml:18-31`). D3D11/Dxgi are listed only for other code.

Call sequence (`src/decoder/mf.rs`; the current file has `decode(au, convert)` and rayon):
1. `CoInitializeEx(None, COINIT_MULTITHREADED)`, error ignored (`:46`).
2. `MFStartup(0x0002_0070, MFSTARTUP_NOSOCKET)` (`:47`).
3. `CoCreateInstance(&CLSID_CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER) -> IMFTransform` (`:51`). The CLSID is `62CE7E72-4C71-4D20-B15D-452831A87D9D` (`:22`).
4. `transform.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)` disables reorder buffering (`:56-58`).
5. Input type:
   - `MFCreateMediaType()`
   - `MF_MT_MAJOR_TYPE=MFMediaType_Video`
   - `MF_MT_SUBTYPE=MFVideoFormat_H264`
   - `MF_MT_INTERLACE_MODE=Progressive`
   - `MF_MT_FRAME_SIZE=(w<<32)|h`
   - then `SetInputType(0, &t, 0)` (`:66-74`).
6. `negotiate_output()`: loop `GetOutputAvailableType(0, idx)` until the subtype is `MFVideoFormat_NV12`, then `SetOutputType`. Read `MF_MT_FRAME_SIZE` (coded size) and `MF_MT_DEFAULT_STRIDE` (abs value) (`:175-200`).
   - The MS decoder does not allocate output samples. The caller allocates one, using `MFCreateMemoryBuffer(max(GetOutputStreamInfo.cbSize, stride*coded_h))` + `MFCreateSample` + `AddBuffer` (`:200-206`).
7. Send `ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING)`, then `NOTIFY_START_OF_STREAM` (`:92-93`).
8. Per access unit:
   - Build the input sample: `MFCreateMemoryBuffer`, `Lock`/copy/`Unlock`/`SetCurrentLength`, `MFCreateSample`, `AddBuffer`, `SetSampleTime`, `SetSampleDuration(333_667)` (`:119-135`).
   - Call `ProcessInput(0, &sample, 0)`. On `MF_E_NOTACCEPTING`, drain and retry (`:106-114`).
9. Drain loop:
   - Reset the output buffer length to 0.
   - Call `ProcessOutput(0, &mut [MFT_OUTPUT_DATA_BUFFER{ pSample: ManuallyDrop::new(out_sample.clone()), pEvents: ManuallyDrop::new(None), .. }], &mut status)`, then `ManuallyDrop::drop(pSample)` (`:137-156`).
   - On `Ok`, read the frame: `ConvertToContiguousBuffer`, then `Lock`.
   - On `MF_E_TRANSFORM_NEED_MORE_INPUT`, break (`:164`).
   - On `MF_E_TRANSFORM_STREAM_CHANGE`, call `negotiate_output()` again (`:165`).
10. On Drop, send `NOTIFY_END_OF_STREAM` and `NOTIFY_END_STREAMING` (`:236-239`).

Other details:
- **Visible size:** `vis = min(coded, expected-from-session)`. This strips 1080 to 1088 macroblock padding (`:197-198`).
- **NV12 to RGBA** (`nv12_to_rgba`, `:249+`):
  - BT.601 limited range, integer: `c=(Y-16)*298; R=(c+409e+128)>>8; G=(c-100d-208e+128)>>8; B=(c+516d+128)>>8`, with `d=U-128`, `e=V-128`.
  - The UV plane is at `stride*coded_h` and interleaved U,V.
  - Rows are processed by rayon `par_chunks_mut` in 16-row chunks.
  - Output is RGBA. For GPUI, swap the store order to B,G,R,A; that costs nothing extra.
- **Packet feed** (`stream.rs:396-414`):
  - Every packet goes in alone, CONFIG included; MF accepts SPS/PPS-only input.
  - A SESSION packet recreates the decoder at the new size.
  - When the next packet is already queued, frames are decoded but not converted (`decode_opt(..., show=video_rx.is_empty())`).
- **zenlink alternative:** hardware MFT with `MF_SA_D3D11_AWARE` + a D3D manager. Its output is NV12, uploaded to D3D11 (`zenlink/ZenshiroDev/crates/zenlink-video/src/decoder.rs:75-128,359-377`).

## 3. GPUI frame display

### Reference apps
- **Sentinel** (gpui 0.2.2):
  - Core converts to BGRA ("GPUI textures are BGRA", `sentinel-gui/src/app.rs:306-307`).
  - `to_render_image` uses `RgbaImage::from_raw(w, h, bgra_bytes)` and then `RenderImage::new(vec![image::Frame::new(buffer)])` (`screen.rs:239-243`). The buffer type is named "Rgba", but the bytes are BGRA.
  - A UI task polls `take_frame()` every **8 ms** (`app.rs:26,155,250`).
  - On each new frame, `if let Some(old) = self.screen.replace(image) { cx.drop_image(old, None); } cx.notify();` (`app.rs:250-256`). Comment: otherwise "each frame leaks one" texture. Stop also drops the image (`:319-321`).
  - Paint uses `canvas(...)` + `window.paint_image(target, Corners::all(px(6.)), image, 0, false)` with an aspect-fit `target` (`screen.rs:101-113`). Note: 0.2.2 has no `image_bounds` argument.
- **rarebox_next** (gpui-pre 0.3.6):
  - Uses `image::ImageBuffer::from_raw(w, h, frame.bgra.clone())`, `image::Frame::new`, then `Arc::new(RenderImage::new(smallvec![image]))` (`src/app/bridge.rs:350-356`).
  - An async `events.recv().await` loop runs `cx.notify()` once per frame (`bridge.rs:15-28,97-108`).
  - The old frame is pushed to `remote_retired_frames`. In the next render, `cx.drop_image(image, Some(window))` is called for each retired frame (`app.rs:1372-1375`, called from `app/shell_ui.rs:1546`).
  - Display uses `img(frame)` (`remote_ui.rs:233`).

### gpui-pre 0.3.16 (registry `R:gpui-pre-0.3.16/src`)
- `pub struct RenderImage` is documented as "A cached and processed image, **in BGRA format**" (`assets.rs:42-43`).
- `pub fn new(data: impl Into<SmallVec<[Frame; 1]>>) -> Self` (`assets.rs:61`), where `Frame = image::Frame` (`assets.rs:4`). Each `new` gets a fresh `ImageId` from an atomic counter. Also `size(frame_index) -> Size<DevicePixels>` and `as_bytes(frame_index)`.
- `pub enum ImageSource` (`elements/img.rs:38`) has `Render(Arc<RenderImage>)` (`:42`) and `Custom(Arc<dyn Fn(&mut Window,&mut App)->Option<Result<Arc<RenderImage>,ImageCacheError>>>)` (`:46`). `impl From<Arc<RenderImage>> for ImageSource` (`:103`).
- `pub fn img(source: impl Into<ImageSource>) -> Img` (`elements/img.rs:197`).
- `Window::paint_image(&mut self, bounds: Bounds<Pixels>, image_bounds: Bounds<Pixels>, corner_radii: Corners<Pixels>, data: Arc<RenderImage>, frame_index: usize, grayscale: bool) -> Result<()>` (`window.rs:5857`). This is the paint phase only. Since 0.3.x there is a **new `image_bounds` argument**; the visible area is `bounds ∩ image_bounds`.
- `Window::drop_image(&mut self, data: Arc<RenderImage>) -> Result<()>` (`window.rs:5995`).
- `App::drop_image(&mut self, image: Arc<RenderImage>, current_window: Option<&mut Window>)` (`app.rs:3495`). It drops from all windows; pass `Some(window)` while inside that window's update.
- **Atlas cache.** `WindowImageAtlasCache` keeps `live_images: FxHashMap<ImageId, Weak<RenderImage>>` (`window.rs:1250`).
  - At `finish_frame`, a tile not painted this frame is evicted if `weak.strong_count()==0` (`window.rs:1315-1345`). `reap_dropped_images` does the same check (`:1402`), called from `app.rs:2454`.
  - Inactive but still-alive images are kept up to `MAX_INACTIVE_IMAGE_ATLAS_BYTES = 64 MiB` (`:1229`).
  - So 0.3.16 frees a dropped `Arc` on its own. Keep calling `drop_image(old)` anyway: it is cheap and works on older pins.
  - Rule: hold exactly one `Arc<RenderImage>` per stream and never clone it into long-lived state.
- **Pixel order on Windows:** `gpui-pre-windows` uses the `gpui-pre-d3d11` renderer.
  - Polychrome atlas textures are `DXGI_FORMAT_B8G8R8A8_UNORM` (`R:gpui-pre-d3d11-0.3.16/src/directx_atlas.rs:227-228`).
  - The render target is also BGRA (`directx_renderer.rs:71`).
  - The asset loader swaps decoded RGBA to BGRA (`platform.rs:3564` `pixel.swap(0, 2)`).
  - **Therefore the bytes given to `RenderImage::new` must be B,G,R,A**, wrapped in an `image::RgbaImage`/`ImageBuffer<Rgba<u8>>` container.
- **Repaint:** `cx.notify()` on the entity when a new frame lands. A UI-side `cx.spawn` loop either awaits a channel (rarebox) or polls a timer (Sentinel, 8 ms). Each new frame is a new `ImageId`, so it is a new atlas upload of `w*h*4` bytes.

## 4. Input mapping to scrcpy control messages (5.0.1, all big-endian)

Message types (`server/.../control/ControlMessage.java:10-32`):

| id | type | id | type |
|---|---|---|---|
| 0 | INJECT_KEYCODE | 12 | UHID_CREATE |
| 1 | INJECT_TEXT | 13 | UHID_INPUT |
| 2 | INJECT_TOUCH_EVENT | 14 | UHID_DESTROY |
| 3 | INJECT_SCROLL_EVENT | 15 | OPEN_HARD_KEYBOARD_SETTINGS |
| 4 | BACK_OR_SCREEN_ON | 16 | START_APP |
| 5 | EXPAND_NOTIFICATION_PANEL | 17 | RESET_VIDEO |
| 6 | EXPAND_SETTINGS_PANEL | 18 | CAMERA_SET_TORCH |
| 7 | COLLAPSE_PANELS | 19 | CAMERA_ZOOM_IN |
| 8 | GET_CLIPBOARD | 20 | CAMERA_ZOOM_OUT |
| 9 | SET_CLIPBOARD | 21 | RESIZE_DISPLAY |
| 10 | SET_DISPLAY_POWER | 22 | SCAN_FILE |
| 11 | ROTATE_DEVICE | | |

Byte layouts (serializer `app/src/control_msg.c:104-141`; parser `ControlMessageReader.java:72-127`):
- **INJECT_KEYCODE**, 14 B: `[0]type=0 [1]action u8 [2]keycode i32 [6]repeat i32 [10]metastate i32`.
- **INJECT_TEXT**: `[0]1 [1]len u32 [5]utf8`. The maximum is 300 bytes (`INJECT_TEXT_MAX_LENGTH`, reader `:17`).
- **INJECT_TOUCH_EVENT**, 32 B: `[0]2 [1]action u8 [2]pointer_id u64 [10]x i32 [14]y i32 [18]screen_w u16 [20]screen_h u16 [22]pressure u16fp [24]action_button i32 [28]buttons i32`.
- **INJECT_SCROLL_EVENT**, 21 B: `[0]3 [1]x i32 [5]y i32 [9]w u16 [11]h u16 [13]hscroll i16fp [15]vscroll i16fp [17]buttons i32`.
- **Small messages:**
  - BACK_OR_SCREEN_ON: `[4, action]`.
  - SET_DISPLAY_POWER: `[10, on u8]`.
  - RESIZE_DISPLAY: `[21, w u16, h u16]` (`control_msg.c:188-191`).
  - START_APP: `[16, len u8, name]`, at most 255 bytes (`control_msg.c:181-183`, `write_string_tiny :96`; reader `parseString(1)` `:172-174`). Name prefixes: `+` force-stops first, `?` searches by app label (`Controller.java:774-783`).
- **Test vectors** (`app/tests/test_control_msg_serialize.c`):
  - touch (`:103-111`): `02 00 12345678 87654321 00000064 000000c8 0438 0780 ffff 00000001 00000001`, meaning x=100, y=200, 1080x1920, pressure 1.0, PRIMARY/PRIMARY.
  - scroll (`:140-146`): `03 00000104 00000402 0438 0780 7FFF 8000 00000001`, meaning hscroll=16 and vscroll=-16.
- **Fixed point** (`app/src/util/binary.h:70,84 @5.0.1`):
  - u16fp: `f*65536`, with 1.0 clamped to `0xffff`.
  - i16fp: `f*32768`, clamped to `0x7fff`.
  - Scroll input range is [-16,16]: the client divides by 16 and clamps to [-1,1]; the server multiplies by 16 (`control_msg.c:130-137`, reader `:123-125`).
- **Pointer ids** (`app/src/control_msg.h:23-27`): `SC_POINTER_ID_MOUSE = UINT64_C(-1)` (`0xFFFFFFFFFFFFFFFF`), `GENERIC_FINGER = -2`, `VIRTUAL_FINGER = -3`. Native scrcpy picks `use_finger ? GENERIC_FINGER : MOUSE` (`input_manager.c:948 @5.0.1`).
- **Mouse events** (`app/src/mouse_sdk.c @5.0.1`):
  - Click: DOWN=0/UP=1, with `pressure = DOWN ? 1.0 : 0.0`, `action_button = the button`, `buttons = buttons_state`.
  - Motion: MOVE=2 if any button is held, else HOVER_MOVE=7 (`:71`).
  - Buttons: LEFT=PRIMARY 1, RIGHT=SECONDARY 2, MIDDLE=TERTIARY 4 (`:19-25`).
  - Server side: pointer -1 with only PRIMARY is injected as a FINGER on SOURCE_TOUCHSCREEN. Hover or non-primary buttons become TOOL_TYPE_MOUSE (`Controller.java:533-545`; `POINTER_ID_MOUSE=-1` at `:75`).
- **Size check:** the server **drops** any positional event whose `screen_w/h != current video size` (`PositionMapper.java:35-39 @5.0.1`). Always send the current SESSION width/height. Native scrcpy sends `.screen_size = im->screen->frame_size` (`input_manager.c:386,741,805 @5.0.1`).
- **Window to frame mapping:** `sc_screen_convert_window_to_frame_coords` (`app/src/screen.c:1313 @5.0.1`) scales by pixel density, subtracts the letterbox rect, uses `x*frame_w/rect.w`, then un-rotates (90°: `x'=y, y'=w-x`).
  - Recipe: `scale=min(bw/fw, bh/fh)`, `rect=centered(fw*scale, fh*scale)`, `x=clamp((px-rect.x)/rect.w,0,1)*fw`, then `min(fw-1)` (Sentinel `screen.rs:231-256`; scrcpyt `render.rs:44-50`).
- **Wheel:** native scrcpy passes SDL wheel notches unchanged (`.hscroll=event->x, .vscroll=event->y`, `input_manager.c:1029-1030 @5.0.1`), with positive vscroll meaning up. zenlink sends `GET_WHEEL_DELTA/120.0` notches (`zenlink-video/src/view.rs:305`). On Windows, GPUI gives `ScrollWheelEvent.delta` as `ScrollDelta::Lines` (or `Pixels` for precision touchpads; Sentinel divides pixels by 50, `screen.rs:173-178`).
- **Keyboard** (`app/src/keyboard_sdk.c @5.0.1`):
  - `convert_keycode` (`:30`) maps Enter→66 (ENTER), Backspace→67 (DEL), Delete→112 (FORWARD_DEL), Esc→111 (ESCAPE), Tab→61, arrows→19/20/21/22 (DPAD_UP/DOWN/LEFT/RIGHT), Home/End→122/123 (MOVE_HOME/END), PgUp/PgDn→92/93.
  - Metastate: SHIFT_ON=0x1, ALT_ON=0x2, CTRL_ON=0x1000, META_ON=0x10000. They are autocompleted from left/right flags (`:197-210`).
  - `repeat` counts held repeats (`:264`).
  - The default mode is "mixed": letters and space go as INJECT_TEXT unless Ctrl/Alt/Meta is held; then they go as keycodes 29-54 (A-Z).
- **Per-project input notes:**
  - zenlink is the cleanest match to 5.0.1 (`zenlink-android/src/control.rs:190-275`).
    - Every touch uses GENERIC_FINGER (-2).
    - Its `u16fp`/`i16fp(h/16)` match upstream.
    - Right click sends BACK_OR_SCREEN_ON down and up; middle sends HOME.
    - Ctrl+V/C/X use the clipboard messages.
    - Other printable characters go as INJECT_TEXT.
  - scrcpyt: pointer `u64::MAX`; button state DOWN (1,1) / MOVE (0,1) / UP (1,0) (`main.rs:616-628`).
  - Deviations to avoid:
    - scrcpy-mask writes f16 pressure bits (0x3C00) and raw scroll values (custom server jar).
    - another sends a raw `dy*120` i16 to its own server.
    - Sentinel's agent protocol is not scrcpy.

## 5. scrcpy-server 5.0.1 launch

- **Push:** push the jar to `/data/local/tmp/scrcpy-server.jar` (`app/src/server.c:21`).
- **Command:** `adb -s SERIAL shell CLASSPATH=/data/local/tmp/scrcpy-server.jar app_process / com.genymobile.scrcpy.Server 5.0.1 scid=%08x log_level=info [key=value ...]` (`server.c:222-269 @5.0.1`). The `"/"` is unused (`:251`).
- **Version check:** argv[0] must equal the jar's `BuildConfig.VERSION_NAME` exactly, or the server throws (`Options.java:329 @5.0.1`).
- **Unknown keys** only log `Ln.w("Unknown server option")` (`:572`).
- **scid:** a 31-bit non-negative int (`Options.java:26`).
- **Options emitted** by the client (`server.c @5.0.1`), only when non-default:
  - `video=false`, `video_bit_rate=`, `audio=false`, `video_codec=`, `max_size=`, `max_fps=`, `tunnel_forward=true` (`:332`), `control=false`, `display_id=`, `show_touches=true`, `stay_awake=true`, `video_codec_options=`, `video_encoder=`, `power_off_on_close=true`, `clipboard_autosync=false`, `cleanup=false`, `power_on=false`
  - `new_display=%s` (`:422`)
  - `flex_display=true` (`:425`)
  - `display_ime_policy=local|fallback|hide` (`:431`)
  - `vd_destroy_content=false` (`:435`)
  - `vd_system_decorations=false` (`:438`)
  - `keep_active=true` (`:441`)
- **Server-side keys** (`Options.java @5.0.1` cases) add `send_device_meta`, `send_frame_meta`, `send_dummy_byte`, `send_stream_meta` and `raw_stream`. Defaults:
  - `vdDestroyContent=true`, `vdSystemDecorations=true` (`:68-69`)
  - `flexDisplay=false`, `keepActive=false` (`:70-72`)
  - `displayImePolicy=-1` (`:55`)
  - `sendDummyByte=true`, `sendStreamMeta=true` (`:87-88`)
- **`new_display` format** (`parseNewDisplay`, `Options.java:642`): `""`, `WxH/DPI`, `WxH`, or `/DPI`. Use a bare `new_display` value such as `new_display=1920x1080/240`.
- **`display_ime_policy` values:** `local`, `fallback`, `hide`; anything else throws (`:695-706`).
- **No `start_app` server option.** Starting an app is control message 16, sent after connect (`app/src/scrcpy.c:997-1008`).
- **Tunnel:**
  - Socket name: `"scrcpy_" + %08x(scid)` (`server.c:1074`; server `DesktopConnection.java:53`).
  - forward mode: `adb forward tcp:PORT localabstract:scrcpy_XXXXXXXX` + `tunnel_forward=true`.
  - reverse mode: `adb reverse localabstract:scrcpy_XXXXXXXX tcp:PORT`; the client listens and accepts.
- **Socket order:** always **video, audio, control**, skipping disabled ones (`DesktopConnection.java:56-100 @5.0.1`).
  - In forward mode the server `accept`s and writes **one 0x00 byte only on the first socket** (`:70,78,86`). The client retries connect plus a 1-byte read, 100 attempts × 100 ms, on the first socket only (`server.c:490-505,663`). The other sockets just connect.
  - Set `TCP_NODELAY` on control (`:712`).
  - Remove the tunnel after connecting.
- **Device meta:** 64 bytes UTF-8 device name, NUL-padded, sent on the **first** socket (`SC_DEVICE_NAME_FIELD_LENGTH 64`, `app/src/server.h:16`; `server.c:596-607,725`).
- **Video stream** (`app/src/demuxer.c @5.0.1`; `Streamer.java:17-19,48,91,107 @5.0.1`):
  1. Codec id u32 BE: `0x68323634` "h264", `h265`=`0x68323635`, `av1`=`0x00617631`. A value of `0` means disabled; `1` means config error.
  2. **SESSION packet** (12 B, sent first, again on every resize or rotation):
     - byte0 bit7 = 1 (`header[0] & 0x80`, `demuxer.c:122-123`);
     - `header[3] & 1` = client_resized (`:132`);
     - bytes 4..8 = width u32, 8..12 = height u32.
     - It has no payload. **There is no width/height after the codec id in v4+**; the old 2.x 12-byte codec meta is gone.
  3. **Media packet:** `pts_flags u64 | len u32 | payload`.
     - Bit 63 = 0.
     - CONFIG = bit **62**, KEY_FRAME = bit **61**, `PTS_MASK = (1<<61)-1` (`demuxer.c:14-17`). A config packet has `pts_flags = CONFIG` only.
     - The demuxer errors on a non-session first header (`:244`).
     - Native scrcpy merges config into the next packet for H.264/H.265 (`:279,317`); v5.1 merges it into every key frame.
- **Survey projects that target 5.0.1:**
  - handset (`app/src/server.rs:15,111-131`): `scid={:08x} log_level=info tunnel_forward=true audio=.. audio_codec=raw control=true video_codec=h264 max_size= max_fps= video_bit_rate=`.
  - zenlink (`zenlink-android/src/mirror.rs:293-337`): tries reverse, then forward; adds `new_display=... flex_display=true` and `clipboard_autosync=false`.
  - scrcpy-agent (`src/android/session.rs:772-777`): `send_dummy_byte=true send_device_meta=true send_frame_meta=true send_stream_meta=true cleanup=true power_on=true`.
