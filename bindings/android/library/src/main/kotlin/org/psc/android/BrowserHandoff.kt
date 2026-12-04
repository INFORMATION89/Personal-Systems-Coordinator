package org.psc.android

import android.app.Activity
import android.content.ActivityNotFoundException
import android.net.Uri
import androidx.browser.customtabs.CustomTabsIntent

/** Opens GitHub's device verification page using the user's browser. */
object BrowserHandoff {
    fun openGitHubDeviceVerification(activity: Activity, verificationUrl: String): Boolean {
        val url = Uri.parse(verificationUrl)
        if (url.scheme != "https" || url.host != "github.com" || url.userInfo != null) return false
        return try {
            CustomTabsIntent.Builder().build().launchUrl(activity, url)
            true
        } catch (_: ActivityNotFoundException) {
            false
        }
    }
}
