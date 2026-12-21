package com.timbre.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import com.timbre.app.ui.TimbreApp
import com.timbre.app.ui.TimbreTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            TimbreTheme {
                TimbreApp()
            }
        }
    }
}
