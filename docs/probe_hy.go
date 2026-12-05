package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/injoyai/tdx"
	_ "github.com/injoyai/tdx/extend/httpserver"
)

var hosts = []string{
	"119.97.185.59:7709",
	"122.51.120.217:7709",
	"124.71.187.122:7709",
	"124.71.9.153:7709",
}

func main() {
	// 预置空代码表，跳过启动期全市场代码拉取（W263 经验：否则多主机超时 panic）
	tdx.DefaultCodes = tdx.NewCodesBase()

	cli, err := tdx.DialHostsRange(hosts)
	if err != nil {
		fmt.Fprintln(os.Stderr, "dial:", err)
		os.Exit(1)
	}
	defer cli.Close()

	hy, err := cli.GetTdxHy()
	if err != nil {
		fmt.Fprintln(os.Stderr, "GetTdxHy:", err)
		os.Exit(1)
	}
	zs, err := cli.GetTdxZs()
	if err != nil {
		fmt.Fprintln(os.Stderr, "GetTdxZs:", err)
		os.Exit(1)
	}

	type hyRow struct {
		Market uint8  `json:"market"`
		Code   string `json:"code"`
		TdxHy  string `json:"tdx_hy"`
		SwHy   string `json:"sw_hy"`
	}
	type zsRow struct {
		Name    string `json:"name"`
		Code    string `json:"code"`
		Type    uint16 `json:"type"`
		SubType uint16 `json:"sub_type"`
		Ref     string `json:"ref"`
	}

	hys := make([]hyRow, 0, len(hy))
	for _, r := range hy {
		if r == nil {
			continue
		}
		hys = append(hys, hyRow{r.Market, r.Code, r.TdxHy, r.SwHy})
	}
	zss := make([]zsRow, 0, len(zs))
	for _, r := range zs {
		if r == nil {
			continue
		}
		zss = append(zss, zsRow{r.Name, r.Code, r.Type, r.SubType, r.Ref})
	}

	b1, _ := json.MarshalIndent(hys, "", "  ")
	b2, _ := json.MarshalIndent(zss, "", "  ")
	if err := os.WriteFile("/tmp/tdx_hy.json", b1, 0644); err != nil {
		fmt.Fprintln(os.Stderr, "write hy:", err)
		os.Exit(1)
	}
	if err := os.WriteFile("/tmp/tdx_zs.json", b2, 0644); err != nil {
		fmt.Fprintln(os.Stderr, "write zs:", err)
		os.Exit(1)
	}
	fmt.Printf("OK hy=%d zs=%d\n", len(hys), len(zss))
}
