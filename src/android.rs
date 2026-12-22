//! Android bits that egui/winit do not cover, reached through JNI: the system clipboard and
//! the window insets (status bar, display cutout, navigation bar and the on-screen keyboard).

use jni::objects::{JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

unsafe extern "C" {
    fn __android_log_write(prio: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
}

/// Writes to logcat under the "donat" tag (`adb logcat -s donat`).
pub fn log(msg: &str) {
    let text = std::ffi::CString::new(msg.replace('\0', "")).unwrap_or_default();
    unsafe { __android_log_write(4, c"donat".as_ptr(), text.as_ptr()) };
}

/// The running app, set first thing in `android_main`. `ndk_context` only knows the Application
/// context, which has no window, so window and activity calls go through the real Activity here.
static APP: std::sync::OnceLock<winit::platform::android::activity::AndroidApp> = std::sync::OnceLock::new();

pub fn init(app: &winit::platform::android::activity::AndroidApp) {
    let _ = APP.set(app.clone());
}

fn with_activity<T>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    // Permanent: attaching and detaching the render thread on every call stalls frames.
    let mut env = vm.attach_current_thread_permanently().ok()?;
    // Asked each time: the Activity object changes when Android recreates it (rotation, resize).
    let raw = APP.get().map(|a| a.activity_as_ptr()).unwrap_or(ctx.context());
    let activity = unsafe { JObject::from_raw(raw.cast()) };
    let r = f(&mut env, &activity);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe(); // prints the Java stack trace to logcat
        let _ = env.exception_clear(); // a Java exception must not leak into the next call
    }
    r.map_err(|e| log(&format!("JNI call failed: {e}"))).ok()
}

fn clipboard_manager<'a>(env: &mut JNIEnv<'a>, activity: &JObject) -> jni::errors::Result<JObject<'a>> {
    let name = env.new_string("clipboard")?;
    env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[JValue::Object(&name)])?.l()
}

/// Text on the system clipboard. Android 10+ only allows this while Donat has focus.
pub fn clipboard_get() -> Option<String> {
    with_activity(|env, act| {
        let cm = clipboard_manager(env, act)?;
        let clip = env.call_method(&cm, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?.l()?;
        if clip.is_null() {
            return Ok(None);
        }
        let item = env.call_method(&clip, "getItemAt", "(I)Landroid/content/ClipData$Item;", &[JValue::Int(0)])?.l()?;
        let text = env.call_method(&item, "coerceToText", "(Landroid/content/Context;)Ljava/lang/CharSequence;", &[JValue::Object(act)])?.l()?;
        if text.is_null() {
            return Ok(None);
        }
        let s = env.call_method(&text, "toString", "()Ljava/lang/String;", &[])?.l()?;
        let s: String = env.get_string(&JString::from(s))?.into();
        Ok(Some(s))
    })
    .flatten()
    .filter(|s| !s.is_empty())
}

pub fn clipboard_set(text: &str) {
    with_activity(|env, act| {
        let cm = clipboard_manager(env, act)?;
        let (label, value) = (env.new_string("Donat")?, env.new_string(text)?);
        let clip = env
            .call_static_method(
                "android/content/ClipData",
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                &[JValue::Object(&label), JValue::Object(&value)],
            )?
            .l()?;
        env.call_method(&cm, "setPrimaryClip", "(Landroid/content/ClipData;)V", &[JValue::Object(&clip)])?;
        Ok(())
    });
}

fn sdk(env: &mut JNIEnv) -> jni::errors::Result<i32> {
    env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()
}

/// Whether Donat may read other apps' media folders (WhatsApp statuses live in
/// Android/media/com.whatsapp). Android 11+ needs "All files access"; older versions need the
/// storage permission.
pub fn has_storage_access() -> bool {
    with_activity(|env, act| {
        if sdk(env)? >= 30 {
            env.call_static_method("android/os/Environment", "isExternalStorageManager", "()Z", &[])?.z()
        } else {
            let p = env.new_string("android.permission.READ_EXTERNAL_STORAGE")?;
            Ok(env.call_method(act, "checkSelfPermission", "(Ljava/lang/String;)I", &[JValue::Object(&p)])?.i()? == 0)
        }
    })
    .unwrap_or(false)
}

/// Opens the system screen that grants storage access (Donat re-checks when it gets focus back).
pub fn request_storage_access() {
    with_activity(|env, act| {
        if sdk(env)? >= 30 {
            let pkg = env.call_method(act, "getPackageName", "()Ljava/lang/String;", &[])?.l()?;
            let pkg: String = env.get_string(&JString::from(pkg))?.into();
            let uri_s = env.new_string(format!("package:{pkg}"))?;
            let uri = env.call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&uri_s)])?.l()?;
            let action = env.new_string("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION")?;
            let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;Landroid/net/Uri;)V", &[JValue::Object(&action), JValue::Object(&uri)])?;
            if env.call_method(act, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)]).is_err() {
                // Some phones lack the per-app screen: open the list of apps instead.
                let _ = env.exception_clear();
                let action = env.new_string("android.settings.MANAGE_ALL_FILES_ACCESS_PERMISSION")?;
                let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;)V", &[JValue::Object(&action)])?;
                env.call_method(act, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)])?;
            }
        } else {
            let s = env.find_class("java/lang/String")?;
            let p = env.new_string("android.permission.READ_EXTERNAL_STORAGE")?;
            let arr = env.new_object_array(2, s, &p)?;
            let w = env.new_string("android.permission.WRITE_EXTERNAL_STORAGE")?;
            env.set_object_array_element(&arr, 1, w)?;
            env.call_method(act, "requestPermissions", "([Ljava/lang/String;I)V", &[JValue::Object(&arr), JValue::Int(7)])?;
        }
        Ok(())
    });
}

/// Back from the home page: send Donat to the background like other apps do, keeping its state.
pub fn move_to_back() {
    with_activity(|env, act| env.call_method(act, "moveTaskToBack", "(Z)Z", &[JValue::Bool(1)]).map(|_| ()));
}

/// Insets in physical pixels: [left, top, right, bottom] for system bars and cutouts, and the
/// keyboard's height (0 when hidden).
pub fn insets() -> Option<([f32; 4], f32)> {
    with_activity(|env, act| {
        let window = env.call_method(act, "getWindow", "()Landroid/view/Window;", &[])?.l()?;
        let decor = env.call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?.l()?;
        let wi = env.call_method(&decor, "getRootWindowInsets", "()Landroid/view/WindowInsets;", &[])?.l()?;
        if wi.is_null() {
            return Ok(None); // not attached yet
        }
        let sdk = env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()?;
        let sides = |env: &mut JNIEnv, ins: &JObject| -> jni::errors::Result<[f32; 4]> {
            let mut v = [0.0; 4];
            for (i, f) in ["left", "top", "right", "bottom"].iter().enumerate() {
                v[i] = env.get_field(ins, f, "I")?.i()? as f32;
            }
            Ok(v)
        };
        if sdk >= 30 {
            let ty = |env: &mut JNIEnv, m: &str| env.call_static_method("android/view/WindowInsets$Type", m, "()I", &[]).and_then(|v| v.i());
            let bars = ty(env, "systemBars")? | ty(env, "displayCutout")?;
            let ime = ty(env, "ime")?;
            let get = "(I)Landroid/graphics/Insets;";
            let b = env.call_method(&wi, "getInsets", get, &[JValue::Int(bars)])?.l()?;
            let k = env.call_method(&wi, "getInsets", get, &[JValue::Int(ime)])?.l()?;
            let bars = sides(env, &b)?;
            let kb = sides(env, &k)?[3];
            Ok(Some((bars, kb)))
        } else {
            // API 26–29: system window insets include the keyboard in the bottom value.
            let mut v = [0.0; 4];
            for (i, m) in ["getSystemWindowInsetLeft", "getSystemWindowInsetTop", "getSystemWindowInsetRight", "getSystemWindowInsetBottom"].iter().enumerate() {
                v[i] = env.call_method(&wi, m, "()I", &[])?.i()? as f32;
            }
            let stable = env.call_method(&wi, "getStableInsetBottom", "()I", &[])?.i()? as f32;
            let kb = (v[3] - stable).max(0.0);
            v[3] = stable;
            Ok(Some((v, kb)))
        }
    })
    .flatten()
}

static LOGIN: std::sync::OnceLock<jni::objects::GlobalRef> = std::sync::OnceLock::new();

/// dev.donat.Login (android/java), loaded from the dex bundled in this library.
fn login_class(env: &mut JNIEnv, act: &JObject) -> jni::errors::Result<jni::objects::GlobalRef> {
    if let Some(c) = LOGIN.get() {
        return Ok(c.clone());
    }
    // A direct ByteBuffer wants a writable pointer; this copy lives for the whole run, once.
    let dex: &'static mut [u8] = Box::leak(include_bytes!("../android/classes.dex").to_vec().into_boxed_slice());
    let buf = unsafe { env.new_direct_byte_buffer(dex.as_mut_ptr(), dex.len())? };
    let parent = env.call_method(act, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
    let loader = env.new_object("dalvik/system/InMemoryDexClassLoader", "(Ljava/nio/ByteBuffer;Ljava/lang/ClassLoader;)V", &[JValue::Object(&buf), JValue::Object(&parent)])?;
    let name = env.new_string("dev.donat.Login")?;
    let cls = env.call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?.l()?;
    let g = env.new_global_ref(cls)?;
    Ok(LOGIN.get_or_init(|| g).clone())
}

/// Shows a sign-in page over Donat. False when it could not be opened.
pub fn login_open(url: &str, title: &str) -> bool {
    with_activity(|env, act| {
        let c = login_class(env, act)?;
        let (u, t) = (env.new_string(url)?, env.new_string(title)?);
        env.call_static_method(<&jni::objects::JClass>::from(c.as_obj()), "open", "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(act), JValue::Object(&u), JValue::Object(&t)])?;
        Ok(())
    })
    .is_some()
}

/// 1 while the sign-in page is open, 2 once it was closed.
pub fn login_state() -> i32 {
    with_activity(|env, act| {
        let c = login_class(env, act)?;
        env.call_static_method(<&jni::objects::JClass>::from(c.as_obj()), "state", "()I", &[])?.i()
    })
    .unwrap_or(0)
}

/// The sign-in WebView's cookies for url, as "a=1; b=2".
pub fn login_cookies(url: &str) -> Option<String> {
    with_activity(|env, act| {
        let c = login_class(env, act)?;
        let u = env.new_string(url)?;
        let s = env.call_static_method(<&jni::objects::JClass>::from(c.as_obj()), "cookies", "(Ljava/lang/String;)Ljava/lang/String;", &[JValue::Object(&u)])?.l()?;
        if s.is_null() {
            return Ok(None);
        }
        Ok(Some(env.get_string(&s.into())?.into()))
    })
    .flatten()
}

/// Where Android unpacked the app's native libraries; the bundled ffmpeg lives there.
pub fn native_lib_dir() -> Option<String> {
    with_activity(|env, act| {
        let info = env.call_method(act, "getApplicationInfo", "()Landroid/content/pm/ApplicationInfo;", &[])?.l()?;
        let dir = env.get_field(&info, "nativeLibraryDir", "Ljava/lang/String;")?.l()?;
        Ok(env.get_string(&dir.into())?.into())
    })
}
