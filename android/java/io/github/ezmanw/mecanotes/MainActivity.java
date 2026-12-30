package io.github.ezmanw.mecanotes;

import android.os.Bundle;
import android.view.WindowManager.LayoutParams;

/** The app itself is Rust. This only undoes NativeActivity's habit of opening the keyboard at launch. */
public class MainActivity extends android.app.NativeActivity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().setSoftInputMode(LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN | LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
    }
}
