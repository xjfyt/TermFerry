package io.termferry.mobile;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.graphics.Bitmap;
import android.text.TextUtils;
import android.view.Gravity;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import java.io.FilterInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.util.Map;
import java.util.function.Consumer;

/** A sibling of the privileged application view, never a page within it. */
@SuppressLint("ViewConstructor") // The view can only be created with a live SSH rule.
final class TunnelBrowser extends LinearLayout {
    private static final String POLICY = "default-src 'self'; base-uri 'self'; object-src 'none'; "
        + "frame-src 'none'; frame-ancestors 'none'; worker-src 'none'; form-action 'self'; "
        + "script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; "
        + "img-src 'self' data: blob:; sandbox allow-same-origin allow-scripts allow-forms";
    final BrowserRoute route;
    private final WebView page;
    private final TextView caption;
    private final ProgressBar progress;
    private final Button previous, next;
    private final Consumer<Boolean> finish;
    private volatile boolean stopped;
    private boolean failed;

    @SuppressLint("SetJavaScriptEnabled")
    TunnelBrowser(Activity activity, BrowserRoute route, Consumer<Boolean> finish) {
        super(activity);
        this.route = route;
        this.finish = finish;
        setBackgroundColor(0xff1c2031);
        setOrientation(VERTICAL);
        setClickable(true);
        setImportantForAutofill(IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        setImportantForContentCapture(IMPORTANT_FOR_CONTENT_CAPTURE_NO_EXCLUDE_DESCENDANTS);
        setSaveFromParentEnabled(false);

        page = new WebView(activity);
        page.setSaveEnabled(false);
        page.setLongClickable(false);
        page.setOnLongClickListener(v -> true);
        page.setDownloadListener((url, agent, disposition, mime, size) -> failure());
        WebSettings settings = page.getSettings();
        settings.setBlockNetworkLoads(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setCacheMode(WebSettings.LOAD_NO_CACHE);
        settings.setGeolocationEnabled(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setJavaScriptCanOpenWindowsAutomatically(false);
        settings.setSupportMultipleWindows(true);
        settings.setBuiltInZoomControls(true);
        settings.setDisplayZoomControls(false);
        settings.setUseWideViewPort(true);
        settings.setLoadWithOverviewMode(true);
        settings.setJavaScriptEnabled(true);

        LinearLayout bar = new LinearLayout(activity);
        bar.setBackgroundColor(0xff282c3e);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        previous = control(bar, "‹", text("后退", "Back"), v -> back());
        next = control(bar, "›", text("前进", "Forward"), v -> page.goForward());
        control(bar, "↻", text("刷新", "Reload"), v -> {
            if (route.allows(page.getUrl())) page.reload();
            else page.loadUrl(route.entry);
        });
        caption = new TextView(activity);
        caption.setTextColor(0xffe1e6f0);
        caption.setGravity(Gravity.CENTER);
        caption.setSingleLine();
        caption.setEllipsize(TextUtils.TruncateAt.END);
        caption.setAccessibilityLiveRegion(ACCESSIBILITY_LIVE_REGION_POLITE);
        bar.addView(caption, new LayoutParams(0, LayoutParams.WRAP_CONTENT, 1));
        control(bar, "×", text("关闭浏览器", "Close browser"), v -> finish.accept(false));
        addView(bar, new LayoutParams(LayoutParams.MATCH_PARENT, dp(48)));
        progress = new ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal);
        progress.setMax(100);
        addView(progress, new LayoutParams(LayoutParams.MATCH_PARENT, dp(3)));
        addView(page, new LayoutParams(LayoutParams.MATCH_PARENT, 0, 1));

        page.setWebViewClient(new Client());
        page.setWebChromeClient(new WebChromeClient() {
            @Override public void onProgressChanged(WebView view, int value) {
                if (!stopped) progress.setProgress(value);
            }
        });
    }

    void start() {
        controls();
        page.requestFocus();
        page.loadUrl(route.entry);
    }

    void back() {
        if (page.canGoBack()) page.goBack();
        else finish.accept(false);
    }

    void destroy() {
        stopped = true;
        removeView(page);
        page.destroy();
    }

    private int dp(int value) { return Math.round(getResources().getDisplayMetrics().density * value); }

    private String text(String zh, String en) { return route.zh ? zh : en; }

    private Button control(LinearLayout bar, String symbol, String label, OnClickListener action) {
        Button button = new Button(getContext(), null, android.R.attr.borderlessButtonStyle);
        button.setText(symbol);
        button.setTextSize(25);
        button.setPadding(0, 0, 0, 0);
        button.setContentDescription(label);
        button.setOnClickListener(action);
        bar.addView(button, new LayoutParams(dp(48), dp(48)));
        return button;
    }

    private void controls() {
        previous.setEnabled(page.canGoBack());
        next.setEnabled(page.canGoForward());
    }

    private void failure() {
        if (stopped) return;
        failed = true;
        caption.setTextColor(0xffffb5ad);
        caption.setText(text("加载失败，请刷新", "Failed · Reload"));
        progress.setVisibility(INVISIBLE);
        controls();
    }

    private final class Client extends WebViewClient {
        @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            if (!stopped && request.isForMainFrame() && route.allows(request.getUrl().toString())) return false;
            if (request.isForMainFrame()) failure();
            return true;
        }

        @Override public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            if (!stopped) {
                try {
                    return fetch(request);
                } catch (IOException | RuntimeException ignored) {
                    // Never fall back to a WebView network load, even after an error.
                    if (request.isForMainFrame()) post(TunnelBrowser.this::failure);
                }
            }
            return new WebResourceResponse("text/plain", "UTF-8", 403, "Blocked", Map.of(), null);
        }

        @Override public void onPageStarted(WebView view, String url, Bitmap favicon) {
            if (stopped) return;
            if (!route.allows(url)) {
                view.stopLoading();
                failure();
                return;
            }
            failed = false;
            caption.setTextColor(0xffe1e6f0);
            caption.setText(text("正在加载…", "Loading…"));
            progress.setVisibility(VISIBLE);
            controls();
        }

        @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (request.isForMainFrame()) failure();
        }

        @Override public void onReceivedHttpError(WebView view, WebResourceRequest request, WebResourceResponse response) {
            if (request.isForMainFrame()) failure();
        }

        @Override public void onPageFinished(WebView view, String url) {
            if (stopped) return;
            progress.setVisibility(INVISIBLE);
            if (!failed) caption.setText(text("SSH 浏览器", "SSH browser"));
            controls();
        }

        @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            if (!stopped) finish.accept(true);
            return true;
        }
    }

    private WebResourceResponse fetch(WebResourceRequest request) throws IOException {
        HttpURLConnection conn = route.fetch(request.getUrl().toString(), request.getMethod());
        try {
            int status = conn.getResponseCode();
            String type = conn.getContentType();
            String mime = type == null ? "application/octet-stream" : type.split(";", 2)[0].trim();
            String charset = null;
            if (type != null) {
                for (String token : type.split(";")) {
                    String[] encoding = token.trim().split("=", 2);
                    if (encoding.length == 2 && "charset".equalsIgnoreCase(encoding[0]))
                        charset = encoding[1].replace("\"", "").trim();
                }
            }
            String extra = conn.getHeaderField("Content-Security-Policy");
            Map<String, String> headers = Map.of(
                "Content-Security-Policy", extra == null ? POLICY : POLICY + ", " + extra,
                "Cache-Control", "no-store", "Referrer-Policy", "no-referrer", "X-DNS-Prefetch-Control", "off");
            InputStream stream = status < 400 ? conn.getInputStream() : conn.getErrorStream();
            if (stream == null) conn.disconnect();
            InputStream data = stream == null ? null : new FilterInputStream(stream) {
                @Override public void close() throws IOException {
                    try { super.close(); } finally { conn.disconnect(); }
                }
            };
            return new WebResourceResponse(mime, charset, status, "HTTP " + status, headers, data);
        } catch (IOException | RuntimeException e) {
            conn.disconnect();
            throw e;
        }
    }
}
