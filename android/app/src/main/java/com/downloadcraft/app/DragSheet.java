package com.downloadcraft.app;

import android.app.Dialog;
import android.content.Context;
import android.view.MotionEvent;
import android.view.VelocityTracker;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewGroup;
import android.view.Window;
import android.view.animation.DecelerateInterpolator;
import android.widget.ScrollView;

/**
 * The scrolling body of a bottom sheet. Pulled down from its top it follows
 * the finger; let go past a third of its height, or with a flick, it closes,
 * otherwise it slides back.
 */
final class DragSheet extends ScrollView {
    private static final float DIM = 0.5f;
    private final Dialog dialog;
    private final int slop;
    private final float flick;
    private float downX, downY, lastY, from;
    private boolean dragging, closing;
    private VelocityTracker speed;

    DragSheet(Context ctx, Dialog dialog, View body) {
        super(ctx);
        this.dialog = dialog;
        slop = ViewConfiguration.get(ctx).getScaledTouchSlop();
        flick = 900 * getResources().getDisplayMetrics().density;
        setOverScrollMode(OVER_SCROLL_NEVER);
        setVerticalScrollBarEnabled(false);
        addView(body);
    }

    /** Puts the sheet at the bottom of the screen and slides it up. */
    void show() {
        dialog.setContentView(this);
        Window w = dialog.getWindow();
        if (w != null) {
            w.setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(android.graphics.Color.TRANSPARENT));
            w.setGravity(android.view.Gravity.BOTTOM);
            w.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            w.setDimAmount(DIM);
        }
        setAlpha(0f);
        dialog.show();
        post(() -> {
            setTranslationY(getHeight());
            setAlpha(1f);
            animate().translationY(0).setDuration(220).setInterpolator(new DecelerateInterpolator()).start();
        });
    }

    @Override
    public boolean dispatchTouchEvent(MotionEvent e) {
        // Raw positions: the view itself moves under the finger.
        if (e.getActionMasked() == MotionEvent.ACTION_DOWN) {
            downX = e.getRawX();
            downY = lastY = e.getRawY();
            dragging = false;
            if (speed != null) speed.recycle();
            speed = VelocityTracker.obtain();
        }
        if (speed != null) {
            MotionEvent raw = MotionEvent.obtain(e);
            raw.setLocation(e.getRawX(), e.getRawY());
            speed.addMovement(raw);
            raw.recycle();
        }
        boolean used = super.dispatchTouchEvent(e);
        lastY = e.getRawY();
        return used;
    }

    /** A pull down that the list has no use for: it is at its top. */
    private boolean pulls(MotionEvent e) {
        float dx = Math.abs(e.getRawX() - downX), dy = e.getRawY() - downY;
        return !closing && getScrollY() == 0 && e.getPointerCount() == 1 && dy > slop && dy > dx && e.getRawY() > lastY;
    }

    private void begin(MotionEvent e) {
        dragging = true;
        animate().cancel();
        from = e.getRawY() - getTranslationY();
    }

    @Override
    public boolean onInterceptTouchEvent(MotionEvent e) {
        if (e.getActionMasked() == MotionEvent.ACTION_MOVE && pulls(e)) {
            begin(e);
            return true;
        }
        return super.onInterceptTouchEvent(e);
    }

    @Override
    @SuppressWarnings("ClickableViewAccessibility")
    public boolean onTouchEvent(MotionEvent e) {
        int a = e.getActionMasked();
        if (!dragging && a == MotionEvent.ACTION_MOVE && pulls(e)) {
            // The list's own scrolling ends here.
            MotionEvent stop = MotionEvent.obtain(e);
            stop.setAction(MotionEvent.ACTION_CANCEL);
            super.onTouchEvent(stop);
            stop.recycle();
            begin(e);
        }
        if (!dragging) return super.onTouchEvent(e);
        if (a == MotionEvent.ACTION_MOVE) {
            follow(Math.max(0, e.getRawY() - from));
        } else if (a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) {
            dragging = false;
            float v = 0;
            if (speed != null) {
                speed.computeCurrentVelocity(1000);
                v = speed.getYVelocity();
            }
            boolean close = a == MotionEvent.ACTION_UP && (v > flick || (getTranslationY() > getHeight() / 3f && v > -flick));
            settle(close);
        }
        return true;
    }

    private void follow(float y) {
        setTranslationY(y);
        dim(y);
    }

    /** The page behind gets lighter as the sheet goes down. */
    private void dim(float y) {
        Window w = dialog.getWindow();
        if (w != null && getHeight() > 0) w.setDimAmount(DIM * (1 - Math.min(1, y / getHeight())));
    }

    private void settle(boolean close) {
        closing = close;
        animate().translationY(close ? getHeight() : 0).setDuration(180).setInterpolator(new DecelerateInterpolator())
                .setUpdateListener(x -> dim(getTranslationY()))
                .withEndAction(() -> {
                    animate().setUpdateListener(null);
                    if (close && dialog.isShowing()) dialog.dismiss();
                }).start();
    }
}
