package dev.vundabar.mobile.core.sync

import android.app.job.JobParameters
import android.app.job.JobService
import dagger.hilt.android.AndroidEntryPoint
import javax.inject.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Network-constrained background replay of the offline progress queue.
 * Scheduled by [ProgressSyncManager]; Hilt injects the manager into the
 * system-created service. The job finishes when the pass completes (or is
 * rescheduled by JobScheduler if the process dies mid-pass).
 */
@AndroidEntryPoint
class ProgressSyncJobService : JobService() {
    @Inject
    lateinit var syncManager: ProgressSyncManager

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    override fun onStartJob(params: JobParameters): Boolean {
        scope.launch {
            val result = runCatching { syncManager.flush() }.getOrNull()
            // If entries remain (still offline / auth needed), ask the system
            // to retry later; otherwise let the job finish.
            val needsRetry = result == null || result.remaining > 0
            jobFinished(params, needsRetry)
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        scope.cancel()
        return true
    }
}
