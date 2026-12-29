package com.omarchy.connect.net

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.util.Log
import com.omarchy.connect.protocol.DEFAULT_PORT
import com.omarchy.connect.protocol.SERVICE_TYPE

data class DiscoveredHost(
    val deviceId: String,
    val displayName: String,
    val host: String,
    val port: Int,
    val fingerprint: String,
    val protocolVersion: Int,
)

/**
 * Discovers `omarchy-connectd` hosts on the local Wi-Fi network via Android NsdManager.
 */
class MdnsDiscovery(
    context: Context,
    private val onHostResolved: (DiscoveredHost) -> Unit,
    private val onHostLost: (String) -> Unit,
) {
    private val nsdManager = context.getSystemService(Context.NSD_SERVICE) as NsdManager
    private var discoveryListener: NsdManager.DiscoveryListener? = null

    fun start() {
        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) {
                Log.d(TAG, "mDNS discovery started for $serviceType")
            }

            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                nsdManager.resolveService(serviceInfo, object : NsdManager.ResolveListener {
                    override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {
                        Log.w(TAG, "Resolve failed ($errorCode) for ${info.serviceName}")
                    }

                    override fun onServiceResolved(info: NsdServiceInfo) {
                        val attrs = info.attributes
                        val id = attrs["id"]?.decodeToString() ?: return
                        val name = attrs["name"]?.decodeToString() ?: info.serviceName
                        val fp = attrs["fp"]?.decodeToString()?.lowercase().orEmpty()
                        val ver = attrs["ver"]?.decodeToString()?.toIntOrNull() ?: 1
                        val host = info.host?.hostAddress ?: return
                        val port = if (info.port > 0) info.port else DEFAULT_PORT
                        onHostResolved(DiscoveredHost(id, name, host, port, fp, ver))
                    }
                })
            }

            override fun onServiceLost(serviceInfo: NsdServiceInfo) {
                onHostLost(serviceInfo.serviceName)
            }

            override fun onDiscoveryStopped(serviceType: String) = Unit
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                Log.e(TAG, "Start discovery failed: $errorCode")
            }
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {
                Log.e(TAG, "Stop discovery failed: $errorCode")
            }
        }
        discoveryListener = listener
        nsdManager.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    fun stop() {
        discoveryListener?.let { nsdManager.stopServiceDiscovery(it) }
        discoveryListener = null
    }

    companion object {
        private const val TAG = "OmarchyMdns"
    }
}
