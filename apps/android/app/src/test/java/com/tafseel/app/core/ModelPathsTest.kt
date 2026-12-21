package com.tafseel.app.core

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelPathsTest {
    @Test
    fun acceptsSafeModelComponents() {
        assertTrue(isSafeModelComponent("bandit-v2"))
        assertTrue(isSafeModelComponent("bandit-v2-multi-int8.onnx"))
    }

    @Test
    fun rejectsUnsafeModelComponents() {
        val unsafe = listOf("..", "a/b", "a\\b", "", ".", "../escape", "/absolute", "a\u0000b")
        for (value in unsafe) {
            assertFalse("expected component to be rejected: `$value`", isSafeModelComponent(value))
        }
    }
}
