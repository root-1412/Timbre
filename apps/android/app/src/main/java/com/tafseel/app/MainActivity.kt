package com.tafseel.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import com.tafseel.app.ui.TafseelApp
import com.tafseel.app.ui.TafseelTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            TafseelTheme {
                TafseelApp()
            }
        }
    }
}
