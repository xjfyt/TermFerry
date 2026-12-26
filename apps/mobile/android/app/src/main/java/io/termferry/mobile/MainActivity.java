package io.termferry.mobile;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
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

    private WebView web;
    private Bridge bridge;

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
            // The WebView already fits the unobscured rectangle, including in freeform windows.
            return new WindowInsets.Builder(insets).setInsets(types, Insets.NONE).build();
        });

        if (Build.VERSION.SDK_INT >= 33) {
            setRecentsScreenshotEnabled(false);
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::handleBack);
        }

        web = new WebView(this);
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

    @Override
    protected void onActivityResult(int code, int status, Intent data) {
        super.onActivityResult(code, status, data);
        if (web != null) bridge.documentResult(code, status, data);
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
