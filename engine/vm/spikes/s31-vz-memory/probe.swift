import Foundation
import Virtualization
func config(shares: Bool, network: Bool, serial: Bool, entropy: Bool, graphics: Bool) -> VZVirtualMachineConfiguration {
 let c = VZVirtualMachineConfiguration(); c.platform = VZGenericPlatformConfiguration(); c.cpuCount=2; c.memorySize=2048*1024*1024
 let boot=VZLinuxBootLoader(kernelURL: URL(fileURLWithPath:"engine/vm/image/build/vmlinuz")); boot.initialRamdiskURL=URL(fileURLWithPath:"engine/vm/image/build/initrd.img"); boot.commandLine="console=hvc0 root=/dev/vda rw"; c.bootLoader=boot
 let d=try! VZDiskImageStorageDeviceAttachment(url: URL(fileURLWithPath:"/tmp/s31-probe-disk.img"), readOnly:false); c.storageDevices=[VZVirtioBlockDeviceConfiguration(attachment:d)]
 if entropy { c.entropyDevices=[VZVirtioEntropyDeviceConfiguration()] }
 if serial { let s=VZVirtioConsoleDeviceSerialPortConfiguration(); let fh=FileHandle(forWritingAtPath:"/dev/null")!; s.attachment=VZFileHandleSerialPortAttachment(fileHandleForReading: try! FileHandle(forReadingFrom: URL(fileURLWithPath:"/dev/null")), fileHandleForWriting:fh); c.serialPorts=[s] }
 if network { let n=VZVirtioNetworkDeviceConfiguration(); n.attachment=VZNATNetworkDeviceAttachment(); c.networkDevices=[n] }
 if shares { let s=VZVirtioFileSystemDeviceConfiguration(tag:"work"); let sh=VZSingleDirectoryShare(directory: VZSharedDirectory(url: URL(fileURLWithPath:"/tmp"), readOnly:false)); s.share=sh; c.directorySharingDevices=[s] }
 if graphics { let g=VZVirtioGraphicsDeviceConfiguration(); g.scanouts=[VZVirtioGraphicsScanoutConfiguration(widthInPixels:1920,heightInPixels:1080)]; c.graphicsDevices=[g] }
 return c
}
let cases: [(String,Bool,Bool,Bool,Bool,Bool)] = [
 ("disk+entropy+serial+network+share",true,true,true,true,false),
 ("no-share",false,true,true,true,false),
 ("no-network",true,false,true,true,false),
 ("no-serial",true,true,false,true,false),
 ("no-entropy",true,true,true,false,false),
 ("plus-graphics",true,true,true,true,true)]
for (name,sh,nw,se,en,gr) in cases { do { try config(shares:sh,network:nw,serial:se,entropy:en,graphics:gr).validateSaveRestoreSupport(); print("\(name): supported") } catch { print("\(name): \(error)") } }
