// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.sync

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

data class DiscoveredDesktopHost(
    val serviceName: String,
    val host: String,
    val port: Int,
)

class LanHostDiscovery(context: Context) {
    companion object {
        const val SERVICE_TYPE = "_kotodama-sync._tcp."
    }

    private val nsdManager = context.getSystemService(Context.NSD_SERVICE) as? NsdManager
    private val _hosts = MutableStateFlow<List<DiscoveredDesktopHost>>(emptyList())
    val hosts: StateFlow<List<DiscoveredDesktopHost>> = _hosts.asStateFlow()

    private var discoveryListener: NsdManager.DiscoveryListener? = null

    fun startDiscovery() {
        val manager = nsdManager ?: return
        if (discoveryListener != null) return

        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(regType: String) {}

            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                if (!serviceInfo.serviceType.contains("_kotodama-sync")) return
                resolveService(manager, serviceInfo)
            }

            override fun onServiceLost(serviceInfo: NsdServiceInfo) {
                _hosts.value = _hosts.value.filterNot { it.serviceName == serviceInfo.serviceName }
            }

            override fun onDiscoveryStopped(serviceType: String) {
                discoveryListener = null
            }

            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                discoveryListener = null
            }

            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {
                discoveryListener = null
            }
        }
        discoveryListener = listener
        runCatching {
            manager.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, listener)
        }.onFailure {
            discoveryListener = null
        }
    }

    fun stopDiscovery() {
        val manager = nsdManager ?: return
        val listener = discoveryListener ?: return
        discoveryListener = null
        runCatching { manager.stopServiceDiscovery(listener) }
    }

    @Suppress("DEPRECATION")
    private fun resolveService(manager: NsdManager, serviceInfo: NsdServiceInfo) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            manager.registerServiceInfoCallback(
                serviceInfo,
                { runnable -> runnable.run() },
                object : NsdManager.ServiceInfoCallback {
                    override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {}

                    override fun onServiceUpdated(info: NsdServiceInfo) {
                        val host = info.hostAddresses.firstOrNull()?.hostAddress ?: return
                        upsertHost(DiscoveredDesktopHost(info.serviceName, host, info.port))
                    }

                    override fun onServiceLost() {}

                    override fun onServiceInfoCallbackUnregistered() {}
                },
            )
        } else {
            manager.resolveService(
                serviceInfo,
                object : NsdManager.ResolveListener {
                    override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {}

                    override fun onServiceResolved(info: NsdServiceInfo) {
                        val host = info.host?.hostAddress ?: return
                        upsertHost(DiscoveredDesktopHost(info.serviceName, host, info.port))
                    }
                },
            )
        }
    }

    private fun upsertHost(host: DiscoveredDesktopHost) {
        val current = _hosts.value.filterNot {
            it.serviceName == host.serviceName || (it.host == host.host && it.port == host.port)
        }
        _hosts.value = current + host
    }
}
