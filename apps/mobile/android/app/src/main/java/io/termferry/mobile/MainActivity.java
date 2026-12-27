package io.termferry.mobile;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Insets;
import android.graphics.Typeface;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.window.OnBackInvokedDispatcher;

import org.json.JSONObject;

import java.io.IOException;
import java.util.Map;

public final class MainActivity extends Activity {
    private static final String ORIGIN = "https://appassets.androidplatform.net/";
    private static final String ENTRY = ORIGIN + "index.html";
    private static final String BRIDGE = "TermFerry";
    private static final Map<String, String> RESOURCES = Map.of(
        ENTRY, "text/html", ORIGIN + "mobile.js", "text/javascript", ORIGIN + "mobile.css", "text/css"
    );

    static { System.loadLibrary("termferry_mobile"); }
    static native String request(String json);
    // Internal use only. The result can contain a private key.
    static native String identity(String json);
    // Native-only device key and browser/recovery envelope.
    static native String sync(String json);

    private WebView web;
    private Bridge bridge;
    private TunnelBrowser browser;
    private AlertDialog recovery;
    private ConnectivityManager.NetworkCallback networkCallback;
    private boolean imeVisible;
    private boolean localTouch;

    private void dispatchEvent(String name) {
        if (web != null && ENTRY.equals(web.getUrl()) && !isDestroyed() && !isFinishing()) {
            web.evaluateJavascript("window.dispatchEvent(new Event('" + name + "'))", null);
        }
    }

    // Switching between Wi-Fi and cellular can keep navigator.onLine true.
    // Wake the same debounced sync scheduler used by the bundled UI. It
    // decides whether this library is active and whether an edit is in progress.
    private void notifyResume() {
        dispatchEvent("termferryResume");
    }

    @Override
    protected void onStart() {
        super.onStart();
        ConnectivityManager manager = getSystemService(ConnectivityManager.class);
        if (manager == null || networkCallback != null) return;
        ConnectivityManager.NetworkCallback callback = new ConnectivityManager.NetworkCallback() {
            @Override
            public void onAvailable(Network network) {
                runOnUiThread(() -> {
                    if (networkCallback == this) notifyResume();
                });
            }
        };
        try {
            manager.registerDefaultNetworkCallback(callback);
            networkCallback = callback;
        } catch (RuntimeException ignored) {
            // If callbacks are restricted, foreground polling still works.
        }
    }

    @Override
    protected void onStop() {
        if (networkCallback != null) {
            ConnectivityManager manager = getSystemService(ConnectivityManager.class);
            try {
                if (manager != null) manager.unregisterNetworkCallback(networkCallback);
            } catch (IllegalArgumentException ignored) {
                // The network service already removed this registration.
            }
            networkCallback = null;
        }
        super.onStop();
    }

    @Override
    protected void onResume() {
        super.onResume();
        notifyResume();
    }

    @Override
    @SuppressLint("SetJavaScriptEnabled")
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().setDecorFitsSystemWindows(false);
        FrameLayout frame = new FrameLayout(this);
        frame.setOnApplyWindowInsetsListener((root, insets) -> {
            int types = WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout()
                | WindowInsets.Type.ime();
            Insets edges = insets.getInsets(types);
            root.setPadding(edges.left, edges.top, edges.right, edges.bottom);
            // Back can hide the IME without blurring xterm's textarea. Do not
            // mistake a freeform window resize or floating keyboard for a hide.
            boolean visible = insets.isVisible(WindowInsets.Type.ime());
            if (imeVisible && !visible) dispatchEvent("termferryImeHidden");
            imeVisible = visible;
            // The WebView already fits the unobscured rectangle, including in freeform windows.
            return new WindowInsets.Builder(insets).setInsets(types, Insets.NONE).build();
        });

        if (Build.VERSION.SDK_INT >= 33) {
            setRecentsScreenshotEnabled(false);
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::handleBack);
        }

        web = new WebView(this) {
            private boolean longPressPlayed;

            @Override public boolean dispatchTouchEvent(MotionEvent event) {
                switch (event.getActionMasked()) {
                    case MotionEvent.ACTION_DOWN -> {
                        localTouch = true;
                        longPressPlayed = false;
                    }
                    case MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_CANCEL, MotionEvent.ACTION_UP ->
                        localTouch = false;
                }
                return super.dispatchTouchEvent(event);
            }

            // The WebView context gesture and the page's selection timer can
            // fire in either order. Play only the first tick for this press.
            @Override public boolean performHapticFeedback(int effect, int flags) {
                if (localTouch && effect == HapticFeedbackConstants.LONG_PRESS) {
                    if (longPressPlayed) return true;
                    longPressPlayed = true;
                }
                return super.performHapticFeedback(effect, flags);
            }
        };
        WebView.setWebContentsDebuggingEnabled(
            (getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0);
        web.setBackgroundColor(0xff0b1120);
        web.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        web.setImportantForContentCapture(View.IMPORTANT_FOR_CONTENT_CAPTURE_NO_EXCLUDE_DESCENDANTS);
        web.setSaveEnabled(false);
        WebSettings settings = web.getSettings();
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setCacheMode(WebSettings.LOAD_NO_CACHE);
        settings.setGeolocationEnabled(false);
        settings.setJavaScriptEnabled(true);

        // JavaScript interfaces are exposed to all frames. Only our bundled document
        // can navigate, its CSP forbids frames, and every resource request is intercepted.
        bridge = new Bridge(this);
        web.setWebViewClient(new LocalClient());
        web.setWebChromeClient(new WebChromeClient());
        web.addJavascriptInterface(bridge, BRIDGE);
        frame.addView(web);
        setContentView(frame);
        web.loadUrl(ENTRY);
    }

    void selectionHaptic() {
        if (!localTouch || web == null || !web.isShown() || !ENTRY.equals(web.getUrl())
                || browser != null || recovery != null || !hasWindowFocus() || isFinishing() || isDestroyed()) return;
        web.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS, 0);
    }

    boolean openLogin(String url) {
        if (web == null || isFinishing() || isDestroyed()) return false;
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE));
            return true;
        } catch (RuntimeException e) {
            return false;
        }
    }

    void confirmRecovery(String code, boolean zh) {
        if (web == null || !hasWindowFocus() || isFinishing() || isDestroyed() || recovery != null) return;
        AlertDialog prompt = new AlertDialog.Builder(this)
            .setTitle(zh ? "显示恢复码？" : "Show recovery code?")
            .setMessage(zh ? "请确认周围安全。恢复码可以解锁账号资料，请抄写并离线保管。"
                : "Check that your screen is private. This code unlocks your account library. Write it down and keep it offline.")
            .setNegativeButton(zh ? "取消" : "Cancel", null)
            .setPositiveButton(zh ? "显示" : "Show", (dialog, which) -> {
                if (dialog != recovery || isFinishing() || isDestroyed()) return;
                AlertDialog reveal = new AlertDialog.Builder(this)
                    .setTitle(zh ? "恢复码" : "Recovery code")
                    .setMessage(code)
                    .setPositiveButton(zh ? "关闭" : "Close", null)
                    .create();
                presentSecurely(reveal);
                TextView message = reveal.findViewById(android.R.id.message);
                if (message != null) {
                    message.setTextIsSelectable(false);
                    message.setLongClickable(false);
                    message.setSaveEnabled(false);
                    message.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
                    message.setImportantForContentCapture(View.IMPORTANT_FOR_CONTENT_CAPTURE_NO);
                    message.setTypeface(Typeface.MONOSPACE);
                }
            }).create();
        presentSecurely(prompt);
    }

    private void presentSecurely(AlertDialog dialog) {
        recovery = dialog;
        dialog.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        dialog.setOnDismissListener(d -> {
            dialog.setMessage(null);
            if (recovery == dialog) recovery = null;
        });
        dialog.show();
        dialog.getWindow().getDecorView().getViewTreeObserver().addOnWindowFocusChangeListener(focused -> {
            if (!focused && recovery == dialog) dialog.dismiss();
        });
    }

    @Override
    protected void onPause() {
        localTouch = false;
        if (recovery != null) {
            recovery.dismiss();
            recovery = null;
        }
        super.onPause();
    }

    @Override
    protected void onActivityResult(int code, int status, Intent data) {
        super.onActivityResult(code, status, data);
        if (web != null) bridge.documentResult(code, status, data);
    }

    void openBrowser(BrowserRoute route) {
        if (!bridge.browser.owns(route)) return;
        if (isFinishing() || isDestroyed() || web == null || !ENTRY.equals(web.getUrl()) || browser != null) {
            browserFinished(route, true);
            return;
        }
        try {
            web.clearFocus();
            web.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
            browser = new TunnelBrowser(this, route, failed -> browserFinished(route, failed));
            ((ViewGroup) web.getParent()).addView(browser);
            browser.start();
        } catch (RuntimeException e) {
            browserFinished(route, true);
        }
    }

    void closeBrowser(BrowserRoute route) {
        if (browser == null || route != browser.route) return;
        TunnelBrowser previous = browser;
        browser = null;
        if (previous.getParent() instanceof ViewGroup parent) parent.removeView(previous);
        previous.destroy();
        if (web != null) web.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_AUTO);
    }

    private void browserFinished(BrowserRoute route, boolean failed) {
        closeBrowser(route);
        if (!bridge.browser.finished(route) || web == null || !ENTRY.equals(web.getUrl())) return;
        // Both tokens are validated fixed-width hexadecimal values.
        web.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_AUTO);
        web.evaluateJavascript("window.termferryBrowserClosed?.({id:'" + route.id
            + "',rule:'" + route.rule + "'" + (failed ? ",error:'browser'" : "") + "})", null);
    }

    void reportFileResult(JSONObject result) {
        if (web == null || !ENTRY.equals(web.getUrl())) return;
        String payload = result.toString().replace("\u2028", "\\u2028").replace("\u2029", "\\u2029");
        web.evaluateJavascript("window.termferryFileResult?.(" + payload + ")", null);
    }

    private final class LocalClient extends WebViewClient {
        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
            return !req.isForMainFrame() || !ENTRY.equals(req.getUrl().toString());
        }

        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest req) {
            String url = req.getUrl().toString();
            String mime = RESOURCES.get(url);
            if (mime != null && req.isForMainFrame() == ENTRY.equals(url) && "GET".equals(req.getMethod())) {
                try {
                    return new WebResourceResponse(mime, "UTF-8", 200, "OK",
                        Map.of("X-Content-Type-Options", "nosniff", "Cache-Control", "no-store",
                            "Content-Security-Policy", "frame-ancestors 'none'; frame-src 'none'; connect-src 'none'"),
                        getAssets().open(url.substring(ORIGIN.length())));
                } catch (IOException ignored) {
                    // Missing assets must never fall through to a network request.
                }
            }
            return new WebResourceResponse("text/plain", "UTF-8", 403, "Forbidden", Map.of(), null);
        }

        @Override
        public void onPageStarted(WebView view, String url, Bitmap favicon) {
            bridge.reset();
        }

        @Override
        public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            // A killed renderer has no terminals left to consume output.
            destroyWebView();
            if (detail.didCrash()) finish();
            else recreate();
            return true;
        }
    }

    @Override
    public void onConfigurationChanged(Configuration config) {
        super.onConfigurationChanged(config);
        if (web != null) {
            web.requestApplyInsets();
            web.invalidate();
        }
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        handleBack();
    }

    private void handleBack() {
        if (browser != null) {
            browser.back();
            return;
        }
        if (web == null) return;
        web.evaluateJavascript("window.termferryBack?.() === true", consumed -> {
            if (web != null && !"true".equals(consumed)) moveTaskToBack(true);
        });
    }

    private void destroyWebView() {
        if (web == null) return;
        bridge.close();
        ((ViewGroup) web.getParent()).removeView(web);
        web.removeJavascriptInterface(BRIDGE);
        web.destroy();
        web = null;
    }

    @Override
    protected void onDestroy() {
        destroyWebView();
        super.onDestroy();
    }
}
